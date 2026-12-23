use crate::handler::{give_up, handle_mail};
use crate::interface::{ListSource, LoadedList, Lookup, UnsendableAddress};
use crate::logic::check_list;
use crate::notify::{Notification, Notifier, notify_or_log};
use crate::retry;
use crate::scanner::{self, MailFolder};
use crate::sender::Sender;
use crate::state::State;
use crate::watcher::{self, MailFolders, WatchEvent};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};
use tokio::sync::mpsc::Receiver;
use tracing::{error, info, warn};

/// How often all mailboxes are scanned, even without being notified. This
/// also retries mails that could not be sent and finds mailboxes whose
/// creation the watcher missed.
pub const RESCAN_INTERVAL: Duration = Duration::from_secs(60);

struct ListMailbox {
    name: String,
    /// The `new` folder of the mailbox of the list.
    new: PathBuf,
}

/// All mailboxes we handle. Mailboxes are added while running, as soon as
/// their folder shows up in the maildir.
pub struct App<S, N> {
    source: S,
    maildir: PathBuf,
    folders: MailFolders,
    sender: Arc<Sender>,
    notifier: N,
    state: State,
    mailboxes: Vec<ListMailbox>,
    known: HashMap<String, usize>,
    /// Mailbox folders that are not (yet) a working mailinglist.
    pending: HashSet<String>,
    /// Lists that cannot be loaded and were already reported since the start.
    reported_lists: HashSet<String>,
    /// See [`App::with_authserv_id`].
    authserv_id: Option<String>,
}

impl<S: ListSource, N: Notifier> App<S, N> {
    pub fn new(
        source: S,
        maildir: PathBuf,
        folders: MailFolders,
        sender: Arc<Sender>,
        notifier: N,
        state: State,
    ) -> Self {
        Self {
            source,
            maildir,
            folders,
            sender,
            notifier,
            state,
            mailboxes: vec![],
            known: HashMap::new(),
            pending: HashSet::new(),
            reported_lists: HashSet::new(),
            authserv_id: None,
        }
    }

    /// Only read `Authentication-Results` written with this authserv-id, i.e.
    /// by our own server. Without it, the topmost one is read.
    pub fn with_authserv_id(mut self, authserv_id: Option<String>) -> Self {
        self.authserv_id = authserv_id;
        self
    }

    pub async fn run(mut self, mut events: Receiver<WatchEvent>) {
        let mut rescan = tokio::time::interval(RESCAN_INTERVAL);
        loop {
            tokio::select! {
                Some(event) = events.recv() => match event {
                    WatchEvent::MailboxFound(name) => self.register(&name).await,
                    WatchEvent::MailArrived(id) => self.scan(id).await,
                },
                _ = rescan.tick() => self.rescan().await,
            }
        }
    }

    async fn rescan(&mut self) {
        let mut names = self.pending.clone();
        match watcher::list_mailboxes(&self.maildir).await {
            Ok(found) => names.extend(found),
            Err(e) => error!("Could not list the mailboxes in {:?}: {e}", self.maildir),
        }
        for name in names {
            self.register(&name).await;
        }
        for id in 0..self.mailboxes.len() {
            self.scan(id).await;
        }
    }

    /// Starts handling the mailbox folder `name`, if it belongs to a mailinglist.
    async fn register(&mut self, name: &str) {
        if self.known.contains_key(name) {
            return;
        }
        let first_try = self.pending.insert(name.to_string());
        match self.lookup(name).await {
            Ok(Lookup::Found(_)) => {}
            Ok(Lookup::Missing) => {
                if first_try {
                    warn!("Ignoring mailbox {name} for now: there is no list for it");
                }
                return;
            }
            Ok(Lookup::Invalid(reason)) => {
                self.report_invalid_list(name, reason).await;
                return;
            }
            Err(e) => {
                error!("Could not look up the list of mailbox {name}: {e}");
                return;
            }
        }
        let new = self.maildir.join(name).join(MailFolder::New);
        let id = self.mailboxes.len();
        if let Err(e) = self.folders.watch(&new, id) {
            error!("Could not watch {new:?}, it is only scanned every minute: {e}");
        }
        self.pending.remove(name);
        self.reported_lists.remove(name);
        self.known.insert(name.to_string(), id);
        self.mailboxes.push(ListMailbox {
            name: name.into(),
            new,
        });
        info!("Handling mailinglist {name}");
        self.scan(id).await;
    }

    /// Looks up the list of a mailbox. A list that [`check_list`] refuses is
    /// [`Lookup::Invalid`]: it would reject every mail.
    async fn lookup(&self, name: &str) -> Result<Lookup<S::List>, S::Error> {
        Ok(match self.source.lookup(name).await? {
            Lookup::Found(loaded) => match check_list(&loaded.list) {
                Ok(()) => Lookup::Found(loaded),
                Err(reason) => Lookup::Invalid(reason),
            },
            other => other,
        })
    }

    /// Reports a list that cannot be loaded, once per start of the program.
    async fn report_invalid_list(&mut self, name: &str, reason: String) {
        if self.reported_lists.insert(name.to_string()) {
            warn!("Not handling mailbox {name} for now: {reason}");
            let notification = Notification::InvalidList {
                mailbox: name.to_string(),
                reason,
            };
            notify_or_log(&self.notifier, notification).await;
        }
    }

    async fn scan(&mut self, id: usize) {
        let (name, new) = {
            let mailbox = &self.mailboxes[id];
            (mailbox.name.clone(), mailbox.new.clone())
        };
        let paths = match scanner::scan(&new).await {
            Ok(paths) => paths,
            Err(e) => {
                error!("Could not scan {new:?}: {e}");
                return;
            }
        };
        let now = SystemTime::now();
        // Without the retry state, trying everything again could hammer a
        // server that is down, so the mails rather wait.
        let paths = match self.state.retries.due(&new, paths, now).await {
            Ok(paths) => paths,
            Err(e) => {
                error!("Could not read retries for {new:?}: {e}");
                return;
            }
        };
        if paths.is_empty() {
            return;
        }
        // A list that disappears or breaks after it was registered: its mails
        // wait for it to be fixed, but not forever.
        let unusable = match self.lookup(&name).await {
            Ok(Lookup::Found(loaded)) => {
                self.reported_lists.remove(&name);
                self.handle_all(&name, &new, &loaded, paths, now).await;
                return;
            }
            Ok(Lookup::Missing) => "The list of this mailbox no longer exists".to_string(),
            Ok(Lookup::Invalid(reason)) => reason,
            Err(e) => {
                error!("Could not look up the list of mailbox {name}: {e}");
                return;
            }
        };
        self.report_invalid_list(&name, unusable.clone()).await;
        for path in paths {
            if self.is_expired(&path, now).await {
                self.give_up(&path, &unusable).await;
            }
        }
    }

    /// Whether `path` has waited in `new` for too long, see [`retry::arrival`].
    async fn is_expired(&self, path: &Path, now: SystemTime) -> bool {
        tokio::fs::metadata(path).await.is_ok_and(|metadata| {
            self.state
                .retries
                .is_expired(retry::arrival(&metadata), now)
        })
    }

    async fn give_up(&self, path: &Path, reason: &dyn std::fmt::Display) {
        match give_up(path, reason, self.sender.owner(), &self.notifier).await {
            Ok(_) => self.forget_retry(path).await,
            Err(io) => error!("Could not move {path:?} to failed: {io}"),
        }
    }

    async fn handle_all(
        &self,
        name: &str,
        new: &Path,
        loaded: &LoadedList<S::List>,
        paths: Vec<PathBuf>,
        now: SystemTime,
    ) {
        let retries = &self.state.retries;
        for invalid in &loaded.invalid_addresses {
            self.report_invalid(name, invalid).await;
        }
        for path in paths {
            let handled = handle_mail(
                &loaded.list,
                &self.state.idents,
                &self.sender,
                &self.notifier,
                self.authserv_id.as_deref(),
                &path,
            )
            .await;
            match handled {
                Ok(outcome) => {
                    self.forget_retry(&path).await;
                    info!("Handled {path:?}: {outcome:?}");
                }
                Err(e) => {
                    if self.is_expired(&path, now).await {
                        self.give_up(&path, &e).await;
                    } else {
                        match retries.failed(new, &path, now).await {
                            Ok(delay) => {
                                error!("Could not handle {path:?}, will retry in {delay:?}: {e}")
                            }
                            Err(db) => error!(
                                "Could not handle {path:?}: {e}. Could not store the retry \
                                 either, so it is tried again with the next scan: {db}"
                            ),
                        }
                    }
                }
            }
        }
    }

    /// A stale entry does no harm: it is removed once the mail is gone.
    async fn forget_retry(&self, path: &Path) {
        if let Err(e) = self.state.retries.forget(path).await {
            error!("Could not forget the retries of {path:?}: {e}");
        }
    }

    async fn report_invalid(&self, list: &str, invalid: &UnsendableAddress) {
        let reported = &self.state.reported;
        match reported.is_reported(&invalid.address).await {
            Ok(true) => return,
            Ok(false) => {}
            Err(e) => {
                error!("Could not look up reported addresses: {e}");
                return;
            }
        }
        warn!(
            "Leaving out invalid address {:?} of {list}: {}",
            invalid.address, invalid.reason
        );
        let notification = Notification::InvalidAddress {
            list: list.to_string(),
            address: invalid.address.clone(),
            reason: invalid.reason.clone(),
        };
        // Only marked once sent, so a failed notification is tried again with
        // the next mail of the list.
        if let Err(e) = self.notifier.notify(&notification).await {
            error!("Could not send notification ({e}): {notification:?}");
            return;
        }
        if let Err(e) = reported.mark_reported(&invalid.address, list).await {
            error!("Could not remember reporting {:?}: {e}", invalid.address);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::interface::mock::MockMailinglist;
    use crate::interface::{LoadedList, MailAddress};
    use crate::notify::RecordingNotifier;
    use crate::retry::RetryConfig;
    use crate::watcher::MaildirWatcher;
    use std::sync::Mutex;
    use tokio::sync::mpsc::channel;

    #[derive(Debug, Clone, thiserror::Error)]
    #[error("database down")]
    struct Down;

    #[derive(Default)]
    struct FakeSource {
        lists: Mutex<HashMap<String, Result<Lookup<MockMailinglist>, Down>>>,
    }

    impl FakeSource {
        fn set(&self, mailbox: &str, lookup: Result<Lookup<MockMailinglist>, Down>) {
            let mut lists = self.lists.lock().unwrap();
            lists.insert(mailbox.to_string(), lookup);
        }
    }

    impl ListSource for FakeSource {
        type List = MockMailinglist;
        type Error = Down;

        async fn lookup(&self, mailbox: &str) -> Result<Lookup<MockMailinglist>, Down> {
            let lists = self.lists.lock().unwrap();
            lists.get(mailbox).cloned().unwrap_or(Ok(Lookup::Missing))
        }
    }

    async fn app(name: &str) -> App<FakeSource, RecordingNotifier> {
        app_with(name, RetryConfig::default()).await
    }

    async fn app_with(name: &str, retry: RetryConfig) -> App<FakeSource, RecordingNotifier> {
        let dir = std::env::temp_dir().join(format!("qedlists2-app-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let maildir = dir.join("maildir");
        std::fs::create_dir_all(&maildir).unwrap();
        let (events, _) = channel(16);
        let (_, folders) = MaildirWatcher::new(maildir.clone(), events).unwrap();
        let owner = MailAddress::new("webmaster@qed-verein.de").unwrap();
        // nothing listens on port 1, these tests must not send anything
        let sender = Arc::new(Sender::new(owner, "smtp://127.0.0.1:1").unwrap());
        let state = State::open(dir.join("state.sqlite"), retry).await.unwrap();
        App::new(
            FakeSource::default(),
            maildir,
            folders,
            sender,
            RecordingNotifier::default(),
            state,
        )
    }

    /// A list that accepts the mail but has nobody to forward it to.
    fn found() -> Result<Lookup<MockMailinglist>, Down> {
        let mut list = MockMailinglist::vorstand();
        list.receivers = vec![];
        Ok(Lookup::Found(LoadedList {
            list,
            invalid_addresses: vec![],
        }))
    }

    fn deliver(app: &App<FakeSource, RecordingNotifier>, mailbox: &str) -> PathBuf {
        let new = app.maildir.join(mailbox).join(MailFolder::New);
        std::fs::create_dir_all(&new).unwrap();
        let path = new.join("1");
        std::fs::write(
            &path,
            "Return-Path: <max@example.org>\nDelivered-To: vorstand@qed-verein.de\n\
From: max@example.org\n\nText\n",
        )
        .unwrap();
        path
    }

    #[tokio::test]
    async fn lists_are_handled_once_they_can_be_looked_up() {
        let mut app = app("later").await;
        let path = deliver(&app, "later");
        app.register("later").await;
        app.source.set("later", Err(Down));
        app.rescan().await;
        assert!(app.known.is_empty() && path.exists());

        app.source.set("later", found());
        app.rescan().await;
        assert_eq!(app.known.get("later"), Some(&0));
        assert!(!path.exists());
        assert!(app.notifier.sent().is_empty());
    }

    #[tokio::test]
    async fn rescan_finds_mailboxes_the_watcher_missed() {
        let mut app = app("missed").await;
        app.source.set("missed", found());
        // No `MailboxFound`, as if inotify had lost the event.
        let path = deliver(&app, "missed");
        std::fs::create_dir_all(app.maildir.join("without-new")).unwrap();
        std::fs::create_dir_all(app.maildir.join(".hidden").join(MailFolder::New)).unwrap();
        app.rescan().await;
        assert_eq!(app.known.get("missed"), Some(&0));
        assert!(!path.exists());
        assert!(!app.pending.contains("without-new") && !app.pending.contains(".hidden"));
    }

    #[tokio::test]
    async fn invalid_lists_are_reported_once() {
        let mut app = app("invalid").await;
        app.source.set("bad", Ok(Lookup::Invalid("broken".into())));
        app.register("bad").await;
        app.rescan().await;
        app.register("bad").await;
        assert!(app.known.is_empty());
        assert_eq!(
            app.notifier.sent(),
            [Notification::InvalidList {
                mailbox: "bad".into(),
                reason: "broken".into()
            }]
        );

        app.source.set("bad", found());
        app.rescan().await;
        assert!(app.known.contains_key("bad"));
    }

    #[tokio::test]
    async fn lists_that_cannot_add_an_ident_are_invalid() {
        let mut app = app("long").await;
        let Ok(Lookup::Found(mut loaded)) = found() else {
            unreachable!()
        };
        loaded.list.from_address =
            MailAddress::new(&format!("{}@qed-verein.de", "x".repeat(60))).unwrap();
        app.source.set("long", Ok(Lookup::Found(loaded)));
        app.register("long").await;
        assert!(app.known.is_empty());
        assert!(matches!(
            app.notifier.sent().as_slice(),
            [Notification::InvalidList { mailbox, .. }] if mailbox == "long"
        ));
    }

    /// Registers `mailbox` with a working list, which then disappears.
    async fn list_disappears(app: &mut App<FakeSource, RecordingNotifier>, mailbox: &str) {
        app.source.set(mailbox, found());
        app.register(mailbox).await;
        assert_eq!(app.known.get(mailbox), Some(&0));
        app.source.set(mailbox, Ok(Lookup::Missing));
    }

    #[tokio::test]
    async fn lists_that_disappear_later_are_reported_once() {
        let mut app = app("gone-young").await;
        list_disappears(&mut app, "gone").await;
        let path = deliver(&app, "gone");
        app.rescan().await;
        app.rescan().await;
        // Waits in `new` while it is young.
        assert!(path.exists());
        assert!(matches!(
            app.notifier.sent().as_slice(),
            [Notification::InvalidList { mailbox, .. }] if mailbox == "gone"
        ));
    }

    #[tokio::test]
    async fn mails_of_lists_that_disappear_later_are_given_up_eventually() {
        let retry = RetryConfig {
            max_age: Duration::ZERO,
            ..RetryConfig::default()
        };
        let mut app = app_with("gone-old", retry).await;
        list_disappears(&mut app, "gone").await;
        let path = deliver(&app, "gone");
        app.rescan().await;
        assert!(!path.exists());
        let failed = app.maildir.join("gone").join(MailFolder::Failed).join("1");
        assert!(failed.exists());
        assert!(matches!(
            app.notifier.sent().as_slice(),
            [Notification::InvalidList { .. }, Notification::GaveUp { mail, .. }] if *mail == failed
        ));
    }
}

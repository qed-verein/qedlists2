use clap::Parser;
use eyre::{Result, WrapErr};
use qedlists2::handler::{give_up, handle_mail};
use qedlists2::idents::IdentStore;
use qedlists2::interface::{MailAddress, Mailinglist};
use qedlists2::notify::{MailNotifier, Notification, Notifier, ReportedAddresses};
use qedlists2::qeddb::mailinglist::{DEFAULT_DOMAIN, Domains, UnsendableAddress};
use qedlists2::qeddb::notification::QedNotificationTexts;
use qedlists2::qeddb::query_mailinglist;
use qedlists2::retry::{self, Retries, RetryConfig};
use qedlists2::scanner;
use qedlists2::scanner::MailFolder;
use qedlists2::sender::{Sender, TransportConfig};
use qedlists2::state;
use qedlists2::watcher::{MailboxWatcher, Watcher};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use tokio::sync::mpsc::{self, channel};
use tracing::{Level, error, info, warn};
use tracing_subscriber::FmtSubscriber;
use tracing_subscriber::util::SubscriberInitExt;

/// How often all mailboxes are scanned, even without being notified. This
/// also retries mails that could not be sent.
const RESCAN_INTERVAL: Duration = Duration::from_secs(60);

const DEFAULT_SMTP_URL: &str = "smtp://localhost:25";

#[derive(Parser)]
#[command(version, about)]
struct Cli {
    /// Path to config file (default: config.toml, if it exists)
    #[arg(short, long)]
    config: Option<PathBuf>,

    #[clap(flatten)]
    settings: Settings,
}

#[derive(Deserialize, Default, clap::Args, Debug, Clone)]
#[serde(deny_unknown_fields)]
struct Settings {
    /// Folder containing the mailboxes of the lists, expected in `<maildir>/<local part>`
    #[arg(long)]
    maildir: Option<PathBuf>,
    /// Connection URL of the qeddb (defaults to `DATABASE_URL`)
    #[arg(long)]
    database_url: Option<String>,
    /// Sqlite file for our state: the originals we can reply to, retries and
    /// reported addresses (default: state.sqlite)
    #[arg(long)]
    state_db: Option<PathBuf>,
    /// How mails are sent (default: smtp)
    #[arg(long, value_enum)]
    transport: Option<TransportKind>,
    /// Smtp server used for sending if `transport` is `smtp`
    /// (default: smtp://localhost:25)
    #[arg(long)]
    smtp_url: Option<String>,
    /// Envelope sender and contact in the `List-*` headers (default: webmaster@<domain>)
    #[arg(long)]
    owner_address: Option<String>,
    /// Our domain (default: qed-verein.de)
    #[arg(long)]
    domain: Option<String>,
    /// Our lists domain (default: lists.<domain>)
    #[arg(long)]
    list_domain: Option<String>,
    /// No reply address (default: no-reply@<domain>)
    #[arg(long)]
    no_reply_address: Option<String>,
    /// Seconds to wait before retrying a mail that failed with a temporary
    /// error, doubled after each further failure (default: 60)
    #[arg(long)]
    retry_first_delay_secs: Option<u64>,
    /// Upper bound for the doubled delay, in seconds (default: 3600)
    #[arg(long)]
    retry_max_delay_secs: Option<u64>,
    /// Hours after its arrival in `new` a mail that keeps failing with a
    /// temporary error is moved to `failed` (default: 72)
    #[arg(long)]
    retry_max_age_hours: Option<u64>,
}

impl Settings {
    /// Takes the values of `self` and falls back to those of `fallback`.
    fn or(self, fallback: Settings) -> Settings {
        Settings {
            maildir: self.maildir.or(fallback.maildir),
            database_url: self.database_url.or(fallback.database_url),
            state_db: self.state_db.or(fallback.state_db),
            transport: self.transport.or(fallback.transport),
            smtp_url: self.smtp_url.or(fallback.smtp_url),
            owner_address: self.owner_address.or(fallback.owner_address),
            domain: self.domain.or(fallback.domain),
            list_domain: self.list_domain.or(fallback.list_domain),
            no_reply_address: self.no_reply_address.or(fallback.no_reply_address),
            retry_first_delay_secs: self
                .retry_first_delay_secs
                .or(fallback.retry_first_delay_secs),
            retry_max_delay_secs: self.retry_max_delay_secs.or(fallback.retry_max_delay_secs),
            retry_max_age_hours: self.retry_max_age_hours.or(fallback.retry_max_age_hours),
        }
    }

    fn retry_config(&self) -> RetryConfig {
        let default = RetryConfig::default();
        RetryConfig {
            first_delay: self
                .retry_first_delay_secs
                .map_or(default.first_delay, Duration::from_secs),
            max_delay: self
                .retry_max_delay_secs
                .map_or(default.max_delay, Duration::from_secs),
            max_age: self.retry_max_age_hours.map_or(default.max_age, |hours| {
                Duration::from_secs(hours.saturating_mul(60 * 60))
            }),
        }
    }
}

#[derive(Deserialize, clap::ValueEnum, Default, Debug, Clone, Copy)]
#[serde(rename_all = "lowercase")]
enum TransportKind {
    /// Pipe mails to the local `sendmail` binary
    Sendmail,
    /// Send mails to the server given by `smtp_url`
    #[default]
    Smtp,
}

impl TransportKind {
    fn into_config(self, smtp_url: Option<String>) -> TransportConfig {
        match self {
            TransportKind::Sendmail => TransportConfig::Sendmail,
            TransportKind::Smtp => {
                TransportConfig::Smtp(smtp_url.unwrap_or_else(|| DEFAULT_SMTP_URL.to_string()))
            }
        }
    }
}

struct ListMailbox {
    name: String,
    /// The `new` folder of the mailbox of the list.
    new: PathBuf,
}

/// All mailboxes we handle. Mailboxes are added while running, as soon as
/// their folder shows up in the maildir.
struct App {
    pool: sqlx::MySqlPool,
    domains: Domains,
    maildir: PathBuf,
    store: IdentStore,
    sender: Sender,
    retries: Retries,
    reported: ReportedAddresses,
    trigger_sender: mpsc::Sender<usize>,
    mailboxes: Vec<ListMailbox>,
    known: HashMap<String, usize>,
    /// Mailbox folders that are not (yet) a working mailinglist.
    pending: HashSet<String>,
}

impl App {
    /// Starts handling the mailbox folder `name`, if it belongs to a mailinglist.
    async fn register(&mut self, name: &str) {
        if self.known.contains_key(name) {
            return;
        }
        let first_try = self.pending.insert(name.to_string());
        let list = match query_mailinglist(&self.pool, name, &self.domains).await {
            Ok(list) => list,
            Err(e) if first_try => {
                warn!("Ignoring mailbox {name} for now: {e}");
                return;
            }
            Err(_) => return,
        };
        let new = self
            .maildir
            .join(list.address().local_part())
            .join(MailFolder::New);
        let id = self.mailboxes.len();
        let watcher = match Watcher::new(new.clone(), self.trigger_sender.clone(), id) {
            Ok(watcher) => watcher,
            Err(e) => {
                warn!("Could not watch {new:?}: {e}");
                return;
            }
        };
        tokio::spawn(watcher.run());
        self.pending.remove(name);
        self.known.insert(name.to_string(), id);
        self.mailboxes.push(ListMailbox {
            name: name.into(),
            new,
        });
        info!("Handling mailinglist {name}");
        self.scan(id).await;
    }

    async fn scan(&self, id: usize) {
        let mailbox = &self.mailboxes[id];
        let paths = match scanner::scan(&mailbox.new).await {
            Ok(paths) => paths,
            Err(e) => {
                error!("Could not scan {:?}: {e}", mailbox.new);
                return;
            }
        };
        let now = SystemTime::now();
        // Without the retry state, trying everything again could hammer a
        // server that is down, so the mails rather wait.
        let paths = match self.retries.due(&mailbox.new, paths, now).await {
            Ok(paths) => paths,
            Err(e) => {
                error!("Could not read retries for {:?}: {e}", mailbox.new);
                return;
            }
        };
        if paths.is_empty() {
            return;
        }
        let list = match query_mailinglist(&self.pool, &mailbox.name, &self.domains).await {
            Ok(list) => list,
            Err(e) => {
                error!("Couldn't query mailbox {} from database: {e}", mailbox.name);
                return;
            }
        };
        let notifier = MailNotifier::new(&self.sender, QedNotificationTexts);
        for invalid in &list.invalid_addresses {
            self.report_invalid(&notifier, &mailbox.name, invalid).await;
        }
        for path in paths {
            match handle_mail(&list, &self.store, &self.sender, &notifier, &path).await {
                Ok(outcome) => {
                    self.forget_retry(&path).await;
                    info!("Handled {path:?}: {outcome:?}");
                }
                Err(e) => {
                    let received = tokio::fs::metadata(&path)
                        .await
                        .map(|metadata| retry::arrival(&metadata));
                    if received.is_ok_and(|received| self.retries.is_expired(received, now)) {
                        match give_up(&path, &e, &notifier).await {
                            Ok(_) => self.forget_retry(&path).await,
                            Err(io) => error!("Could not move {path:?} to failed: {io}"),
                        }
                    } else {
                        match self.retries.failed(&mailbox.new, &path, now).await {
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
        if let Err(e) = self.retries.forget(path).await {
            error!("Could not forget the retries of {path:?}: {e}");
        }
    }

    async fn report_invalid(
        &self,
        notifier: &impl Notifier,
        list: &str,
        invalid: &UnsendableAddress,
    ) {
        match self.reported.is_reported(&invalid.address).await {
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
        if let Err(e) = notifier.notify(&notification).await {
            error!("Could not send notification ({e}): {notification:?}");
            return;
        }
        if let Err(e) = self.reported.mark_reported(&invalid.address, list).await {
            error!("Could not remember reporting {:?}: {e}", invalid.address);
        }
    }
}

const DEFAULT_CONFIG: &str = "config.toml";

/// The default config file is optional, an explicitly given one is not.
fn load_settings(path: Option<&Path>) -> Result<Settings> {
    let (path, required) = match path {
        Some(path) => (path, true),
        None => (Path::new(DEFAULT_CONFIG), false),
    };
    config::Config::builder()
        .add_source(
            config::File::from(path)
                .format(config::FileFormat::Toml)
                .required(required),
        )
        .build()
        .and_then(|c| c.try_deserialize())
        .wrap_err_with(|| format!("Invalid config file {path:?}"))
}

#[tokio::main]
async fn main() -> Result<()> {
    color_eyre::install()?;
    let subscriber = FmtSubscriber::builder()
        .pretty()
        .with_max_level(Level::INFO)
        .finish();
    subscriber.init();

    let cli = Cli::parse();
    let settings = cli.settings.or(load_settings(cli.config.as_deref())?);
    let retry = settings.retry_config();

    let maildir = settings
        .maildir
        .ok_or_else(|| eyre::eyre!("No maildir configured"))?;
    let database_url = settings
        .database_url
        .or_else(|| std::env::var("DATABASE_URL").ok())
        .ok_or_else(|| eyre::eyre!("No database_url configured and DATABASE_URL is not set"))?;
    let domains = Domains::new(
        settings.domain.as_deref().unwrap_or(DEFAULT_DOMAIN),
        settings.list_domain.as_deref(),
        settings.no_reply_address.as_deref(),
    );
    let owner = match settings.owner_address {
        Some(address) => address,
        None => format!("webmaster@{}", domains.domain),
    };
    let owner = MailAddress::new(&owner).wrap_err("Invalid owner_address")?;
    let transport = settings
        .transport
        .unwrap_or_default()
        .into_config(settings.smtp_url);

    let pool = sqlx::MySqlPool::connect(&database_url)
        .await
        .wrap_err("Could not connect to the qeddb")?;
    let state = state::open(settings.state_db.unwrap_or("state.sqlite".into()))
        .await
        .wrap_err("Could not open the state database")?;
    let store = IdentStore::with_pool(state.clone()).await?;
    let retries = Retries::open(state.clone(), retry)
        .await
        .wrap_err("Could not open the retries")?;
    let reported = ReportedAddresses::open(state)
        .await
        .wrap_err("Could not open the reported addresses")?;
    let sender = Sender::new(owner, store.clone(), transport).wrap_err("Invalid smtp_url")?;

    let (trigger_sender, mut trigger_receiver) = channel(4);
    let (discovered_sender, mut discovered_receiver) = channel(64);
    let mailbox_watcher = MailboxWatcher::new(maildir.clone(), discovered_sender)
        .wrap_err_with(|| format!("Could not watch {maildir:?}"))?;
    tokio::spawn(mailbox_watcher.run());

    let mut app = App {
        pool,
        domains,
        maildir,
        store,
        sender,
        retries,
        reported,
        trigger_sender,
        mailboxes: vec![],
        known: HashMap::new(),
        pending: HashSet::new(),
    };

    let mut rescan = tokio::time::interval(RESCAN_INTERVAL);
    loop {
        tokio::select! {
            Some(name) = discovered_receiver.recv() => app.register(&name).await,
            Some(id) = trigger_receiver.recv() => app.scan(id).await,
            _ = rescan.tick() => {
                for name in app.pending.clone() {
                    app.register(&name).await;
                }
                for id in 0..app.mailboxes.len() {
                    app.scan(id).await;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load(content: &str) -> Result<Settings> {
        let file = std::env::temp_dir().join(format!(
            "qedlists2-config-{}-{}.toml",
            std::process::id(),
            rand::random::<u64>()
        ));
        std::fs::write(&file, content).unwrap();
        let result = load_settings(Some(&file));
        std::fs::remove_file(&file).unwrap();
        result
    }

    #[test]
    fn loads_the_config() {
        let settings = load("maildir = \"/m\"\nretry_max_age_hours = 1\n").unwrap();
        assert_eq!(settings.maildir, Some(PathBuf::from("/m")));
        assert_eq!(settings.retry_max_age_hours, Some(1));
        assert!(load("").is_ok());
    }

    #[test]
    fn invalid_config_is_an_error() {
        assert!(load("maildir = ").is_err());
        assert!(load("retry_max_age_hours = \"soon\"").is_err());
        assert!(load("maildri = \"/m\"").is_err());
    }

    #[test]
    fn example_config_is_valid() {
        let example = Path::new(env!("CARGO_MANIFEST_DIR")).join("config.example.toml");
        assert!(load_settings(Some(&example)).unwrap().maildir.is_some());
    }

    #[test]
    fn only_an_explicit_config_file_is_required() {
        let missing = std::env::temp_dir().join("qedlists2-config-missing.toml");
        assert!(load_settings(Some(&missing)).is_err());
    }
}

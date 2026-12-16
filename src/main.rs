use clap::Parser;
use eyre::{Result, WrapErr};
use qedlists2::handler::{give_up, handle_mail};
use qedlists2::idents::IdentStore;
use qedlists2::interface::{MailAddress, Mailinglist};
use qedlists2::notify::{MailNotifier, Notification, Notifier};
use qedlists2::qeddb::mailinglist::{DEFAULT_DOMAIN, Domains};
use qedlists2::qeddb::query_mailinglist;
use qedlists2::retry::{self, Retries, RetryConfig};
use qedlists2::scanner;
use qedlists2::scanner::MailFolder;
use qedlists2::sender::{Sender, TransportConfig};
use qedlists2::watcher::{MailboxWatcher, Watcher};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};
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
    /// Path to config file
    #[arg(short, long, default_value = "config.toml")]
    config: PathBuf,

    #[clap(flatten)]
    settings: Settings,
}

#[derive(Deserialize, Default, clap::Args, Debug, Clone)]
struct Settings {
    /// Folder containing the mailboxes of the lists, expected in `<maildir>/<local part>`
    #[arg(long)]
    maildir: Option<PathBuf>,
    /// Connection URL of the qeddb (defaults to `DATABASE_URL`)
    #[arg(long)]
    database_url: Option<String>,
    /// Sqlite file for the originals we can reply to (default: idents.sqlite)
    #[arg(long)]
    ident_db: Option<PathBuf>,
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
            ident_db: self.ident_db.or(fallback.ident_db),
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
    retries: Retries,
}

/// All mailboxes we handle. Mailboxes are added while running, as soon as
/// their folder shows up in the maildir.
struct App {
    pool: sqlx::MySqlPool,
    domains: Domains,
    maildir: PathBuf,
    store: IdentStore,
    sender: Sender,
    retry: RetryConfig,
    trigger_sender: mpsc::Sender<usize>,
    mailboxes: Vec<ListMailbox>,
    known: HashMap<String, usize>,
    /// Mailbox folders that are not (yet) a working mailinglist.
    pending: HashSet<String>,
    /// (list, address) pairs already reported as invalid. Only in memory, so
    /// a broken entry is reported again after a restart, but not with every
    /// mail of its list.
    reported_invalid: HashSet<(String, String)>,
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
            retries: Retries::new(self.retry),
        });
        info!("Handling mailinglist {name}");
        self.scan(id).await;
    }

    async fn scan(&mut self, id: usize) {
        let mailbox = &mut self.mailboxes[id];
        let paths = match scanner::scan(&mailbox.new).await {
            Ok(paths) => paths,
            Err(e) => {
                error!("Could not scan {:?}: {e}", mailbox.new);
                return;
            }
        };
        mailbox.retries.retain(&paths);
        let now = Instant::now();
        let paths: Vec<PathBuf> = paths
            .into_iter()
            .filter(|path| mailbox.retries.is_due(path, now))
            .collect();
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
        let notifier = MailNotifier::new(&self.sender);
        for invalid in &list.invalid_addresses {
            let key = (mailbox.name.clone(), invalid.address.clone());
            if self.reported_invalid.contains(&key) {
                continue;
            }
            warn!(
                "Leaving out invalid address {:?} of {}: {}",
                invalid.address, mailbox.name, invalid.reason
            );
            let notification = Notification::InvalidAddress {
                list: mailbox.name.clone(),
                address: invalid.address.clone(),
                reason: invalid.reason.clone(),
            };
            // Not marked as reported on failure, so it is tried with the next mail.
            match notifier.notify(&notification).await {
                Ok(()) => {
                    self.reported_invalid.insert(key);
                }
                Err(e) => error!("Could not send notification ({e}): {notification}"),
            }
        }
        for path in paths {
            match handle_mail(&list, &self.store, &self.sender, &notifier, &path).await {
                Ok(outcome) => {
                    mailbox.retries.forget(&path);
                    info!("Handled {path:?}: {outcome:?}");
                }
                Err(e) => {
                    let received = tokio::fs::metadata(&path)
                        .await
                        .map(|metadata| retry::arrival(&metadata));
                    if received.is_ok_and(|received| {
                        mailbox.retries.is_expired(received, SystemTime::now())
                    }) {
                        match give_up(&path, &e, &notifier).await {
                            Ok(_) => mailbox.retries.forget(&path),
                            Err(io) => error!("Could not move {path:?} to failed: {io}"),
                        }
                    } else {
                        let delay = mailbox.retries.failed(&path, now);
                        error!("Could not handle {path:?}, will retry in {delay:?}: {e}");
                    }
                }
            }
        }
    }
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
    let file_settings: Settings = config::Config::builder()
        .add_source(config::File::from(cli.config).required(false))
        .build()
        .and_then(|c| c.try_deserialize())
        .unwrap_or_default();
    let settings = cli.settings.or(file_settings);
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
    let store = IdentStore::open(settings.ident_db.unwrap_or("idents.sqlite".into())).await?;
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
        retry,
        trigger_sender,
        mailboxes: vec![],
        known: HashMap::new(),
        pending: HashSet::new(),
        reported_invalid: HashSet::new(),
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

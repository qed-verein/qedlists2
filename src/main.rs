use clap::Parser;
use eyre::{Result, WrapErr};
use russell_list::app::App;
use russell_list::interface::MailAddress;
use russell_list::notify::MailNotifier;
use russell_list::qeddb::QedListSource;
use russell_list::qeddb::mailinglist::{DEFAULT_DOMAIN, Domains};
use russell_list::qeddb::notification::QedNotificationTexts;
use russell_list::retry::RetryConfig;
use russell_list::sender::{Connector, Sender};
use russell_list::state::State;
use russell_list::watcher::MaildirWatcher;
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc::channel;
use tracing::Level;
use tracing_subscriber::FmtSubscriber;
use tracing_subscriber::util::SubscriberInitExt;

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
    /// Folder containing the mailboxes of the lists, expected in `<maildir>/<list title>/new`
    #[arg(long)]
    maildir: Option<PathBuf>,
    /// Connection URL of the qeddb (defaults to `DATABASE_URL`)
    #[arg(long)]
    database_url: Option<String>,
    /// Sqlite file for our state: the idents of original mails we can reply to, retries and
    /// reported addresses (default: state.sqlite)
    #[arg(long)]
    state_db: Option<PathBuf>,
    /// The authserv-id our server (rspamd) writes into
    /// `Authentication-Results`. Only those headers are trusted. Without it,
    /// the topmost one is trusted, whoever wrote it.
    #[arg(long)]
    authserv_id: Option<String>,
    /// Smtp server used for sending (default: smtp://localhost:25)
    #[arg(long)]
    smtp_url: Option<String>,
    /// Unix socket of the smtp server used for sending, instead of `smtp_url`
    #[arg(long)]
    smtp_socket: Option<PathBuf>,
    /// Envelope sender and contact in the `List-*` headers (default: webmaster@<domain>)
    #[arg(long)]
    owner_address: Option<String>,
    /// Our domain (default: qed-verein.de)
    #[arg(long)]
    domain: Option<String>,
    /// Our lists domain (default: lists.<domain>)
    #[arg(long)]
    list_domain: Option<String>,
    /// Sender of the lists nobody should reply to (default: no-reply@<domain>)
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
            authserv_id: self.authserv_id.or(fallback.authserv_id),
            smtp_url: self.smtp_url.or(fallback.smtp_url),
            smtp_socket: self.smtp_socket.or(fallback.smtp_socket),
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
    let connector = match (settings.smtp_socket, settings.smtp_url) {
        (Some(_), Some(_)) => eyre::bail!("Only one of smtp_url and smtp_socket can be configured"),
        (Some(socket), None) => Connector::Unix(socket),
        (None, url) => {
            let url = url.unwrap_or_else(|| DEFAULT_SMTP_URL.to_string());
            Connector::from_url(&url).wrap_err("Invalid smtp_url")?
        }
    };

    let pool = sqlx::MySqlPool::connect(&database_url)
        .await
        .wrap_err("Could not connect to the qeddb")?;
    let state = State::open(settings.state_db.unwrap_or("state.sqlite".into()), retry)
        .await
        .wrap_err("Could not open the state database")?;
    let sender = Arc::new(Sender::new(owner, connector));
    let notifier = MailNotifier::new(sender.clone(), QedNotificationTexts);

    let (event_sender, events) = channel(64);
    let (watcher, folders) = MaildirWatcher::new(maildir.clone(), event_sender)
        .wrap_err_with(|| format!("Could not watch {maildir:?}"))?;
    tokio::spawn(watcher.run());

    let source = QedListSource {
        pool,
        domains,
        sendable: russell_list::sender::check_sendable,
    };
    if settings.authserv_id.is_none() {
        tracing::warn!(
            "No authserv_id configured: the topmost Authentication-Results header is trusted, whoever wrote it"
        );
    }
    App::new(source, maildir, folders, sender, notifier, state)
        .with_authserv_id(settings.authserv_id)
        .run(events)
        .await;
    Ok(())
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

use clap::Parser;
use eyre::{Result, WrapErr};
use qedlists2::app::App;
use qedlists2::interface::MailAddress;
use qedlists2::notify::MailNotifier;
use qedlists2::qeddb::QedListSource;
use qedlists2::qeddb::mailinglist::{DEFAULT_DOMAIN, Domains};
use qedlists2::qeddb::notification::QedNotificationTexts;
use qedlists2::retry::RetryConfig;
use qedlists2::sender::{Sender, TransportConfig};
use qedlists2::state::State;
use qedlists2::watcher::MaildirWatcher;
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
    let state = State::open(settings.state_db.unwrap_or("state.sqlite".into()), retry)
        .await
        .wrap_err("Could not open the state database")?;
    let sender = Arc::new(Sender::new(owner, transport).wrap_err("Invalid smtp_url")?);
    let notifier = MailNotifier::new(sender.clone(), QedNotificationTexts);

    let (event_sender, events) = channel(64);
    let (watcher, folders) = MaildirWatcher::new(maildir.clone(), event_sender)
        .wrap_err_with(|| format!("Could not watch {maildir:?}"))?;
    tokio::spawn(watcher.run());

    let source = QedListSource { pool, domains };
    App::new(source, maildir, folders, sender, notifier, state)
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

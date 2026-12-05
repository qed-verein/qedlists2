use clap::Parser;
use eyre::{Result, WrapErr};
use qedlists2::interface::mock::MockMailinglist;
use qedlists2::logic::Forwarder;
use qedlists2::scanner;
use qedlists2::sender::Sender;
use qedlists2::watcher::Watcher;
use serde::Deserialize;
use std::path::PathBuf;
use tokio::sync::mpsc::channel;
use tracing::Level;
use tracing_subscriber::FmtSubscriber;
use tracing_subscriber::util::SubscriberInitExt;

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
    maildir: Option<PathBuf>,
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
    let settings: Settings = config::Config::builder()
        .add_source(config::File::from(cli.config).required(false))
        .build()
        .and_then(|c| c.try_deserialize())
        .unwrap_or_default();

    // todo: abstract this merging
    let maildir = cli.settings.maildir.or(settings.maildir).unwrap();

    let mock = MockMailinglist::default();
    let (trigger_sender, mut trigger_receiver) = channel(4);
    trigger_sender
        .send(())
        .await
        .wrap_err("Initial triggering of scan failed")?;
    tokio::spawn(Watcher::new(maildir.join("new"), trigger_sender).run());
    let (action_sender, action_receiver) = channel(4096);
    tokio::spawn(Sender::new(action_receiver).run());

    while trigger_receiver.recv().await.is_some() {
        for path in scanner::scan(maildir.join("new")).await {
            let actions = Forwarder::process(mock.clone(), path)?;
            for action in actions {
                action_sender.send(action).await?;
            }
        }
    }
    Ok(())
}

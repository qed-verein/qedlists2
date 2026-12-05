use std::path::PathBuf;
use tokio::sync::mpsc::channel;
use clap::Parser;
use eyre::Result;
use inotify::Inotify;
use serde::Deserialize;
use tracing::Level;
use tracing_subscriber::FmtSubscriber;
use qedlists2::sender::Sender;
use qedlists2::watcher::Watcher;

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
    maildir: Option<PathBuf>
}

fn main() -> Result<()> {
    let subscriber = FmtSubscriber::builder()
        .pretty()
        .with_max_level(Level::INFO)
        .finish();

    let cli = Cli::parse();
    let mut inotify = Inotify::init()?;
    let settings: Settings = config::Config::builder()
        .add_source(config::File::from(cli.config).required(false))
        .build()
        .and_then(|c| c.try_deserialize())
        .unwrap_or_default();

    // todo: abstract this merging
    let maildir = cli
        .settings
        .maildir
        .or(settings.maildir)
        .unwrap();

    Watcher::spawn(maildir);
    //todo backpressure
    let (sender, receiver) = channel(4096);
    Sender::new(receiver);
    // todo somehow wire up the scanner to the forwarder and give the forwarder the sender side of the channel

    Ok(())
}

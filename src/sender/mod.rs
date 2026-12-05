use crate::logic::Action;
use std::fmt::Debug;
use std::path::{Path, PathBuf};
use mail_parser::MessageParser;
use tokio::sync::mpsc::Receiver;
use tracing::info;

/// handles smtp pool and all the other good lettre stuff
pub struct Sender<MA> {
    receiver: Receiver<(PathBuf, Vec<Action<MA>>)>,
}

impl<MA: Debug> Sender<MA> {
    pub fn new(receiver: Receiver<(PathBuf, Vec<Action<MA>>)>) -> Self {
        Self { receiver }
    }

    pub async fn handle_mail(&self, path: impl AsRef<Path>, actions: Vec<Action<MA>>) {
        let mail = tokio::fs::read(&path).await.unwrap();
        let incoming_mail = MessageParser::new().parse(&mail).unwrap();
        let mut outgoing_mail = lettre::Message::builder();
        let path = path.as_ref();
        info!("Totally sent a mail for this {actions:?} from {path:?}");
    }
    pub async fn run(mut self) {
        loop {
            let Some((path, action)) = self.receiver.recv().await else {
                break;
            };
            self.handle_mail(&path, action).await;
            // todo we should really handle this more gracefully
            // todo also it would be nice to check that the paths at least generally exist on startup (even if it doesn't obsolete the error handling)
            let mut target_path = path.parent().unwrap().parent().unwrap().to_path_buf();
            target_path.push("cur");
            tokio::fs::rename(&path, target_path).await.unwrap();
            info!("Finished handling {path:?}");
        }
    }
}

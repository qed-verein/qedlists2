use crate::logic::Action;
use std::fmt::Debug;
use tokio::sync::mpsc::Receiver;
use tracing::info;

/// handles smtp pool and all the other good lettre stuff
pub struct Sender<MA> {
    receiver: Receiver<Action<MA>>,
}

impl<MA: Debug> Sender<MA> {
    pub fn new(receiver: Receiver<Action<MA>>) -> Self {
        Self { receiver }
    }
    pub async fn run(mut self) {
        loop {
            let Some(action) = self.receiver.recv().await else {
                break;
            };
            info!("Totally sent a mail for this {action:?}")
            // todo atomically move source mail from /new to /cur
        }
    }
}

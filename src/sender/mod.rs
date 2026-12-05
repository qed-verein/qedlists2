use tokio::sync::mpsc::Receiver;
use tracing::info;
use crate::logic::Action;

/// handles smtp pool and all the other good lettre stuff
pub struct Sender{
    receiver: Receiver<Action>
}

impl Sender {
    pub fn new(receiver: Receiver<Action>) -> Self{
        Self { receiver }
    }
    pub async fn run(&mut self) {
        loop {
            let Some(action) = self.receiver.recv().await else {continue};
            info!("Totally sent a mail for this {action:?}")
        }
    }
}
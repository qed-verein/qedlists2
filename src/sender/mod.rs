use crate::logic::Action;
use mail_parser::MessageParser;
use std::fmt::Debug;
use std::path::{Path, PathBuf};
use lettre::address::Address;
use lettre::message::Mailbox;
use tokio::sync::mpsc::Receiver;
use tracing::info;

/// handles smtp pool and all the other good lettre stuff
pub struct Sender<MA> {
    receiver: Receiver<(PathBuf, Vec<Action<MA>>)>,
}

impl<MA: Debug + Into<Address>> Sender<MA> {
    pub fn new(receiver: Receiver<(PathBuf, Vec<Action<MA>>)>) -> Self {
        Self { receiver }
    }

    pub async fn handle_mail(&self, path: impl AsRef<Path>, actions: Vec<Action<MA>>) {
        let mail = tokio::fs::read(&path).await.unwrap();
        let incoming_mail = MessageParser::new().parse(&mail).unwrap();
        for action in actions {
            match action {
                Action::Forward { from, to, x_original_from, reply_to} => {
                    let mut outgoing_mail = lettre::Message::builder().from(Mailbox::new(None, from.into()));
                    if let Some(reply_to) = reply_to {
                        outgoing_mail = outgoing_mail.reply_to(Mailbox::new(None, reply_to.into()));
                    }
                    if let Some(x_original_from) = x_original_from {
                        outgoing_mail = outgoing_mail.from(Mailbox::new(None, x_original_from.into()));
                    }
                    for to_address in to {
                        outgoing_mail = outgoing_mail.to(Mailbox::new(None, to_address.into()));
                    }

                }
                Action::HoldForModeration { .. } => {
                    todo!(
                        "probably throw a warning for now? still need to move it out of incoming I guess? later send control emails"
                    )
                }
                Action::ForwardWithIdent { .. } => {
                    todo!("create identifier and then handle the same as forward")
                }
            }
        }
        let path = path.as_ref();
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

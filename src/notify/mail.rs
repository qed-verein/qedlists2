use super::{Notification, Notifier};
use crate::sender::{SendError, Sender};
use std::sync::Arc;

pub trait NotificationTexts {
    fn subject(&self, notification: &Notification) -> String;
    fn body(&self, notification: &Notification) -> String;
}

pub struct MailNotifier<T> {
    sender: Arc<Sender>,
    texts: T,
}

impl<T: NotificationTexts> MailNotifier<T> {
    pub fn new(sender: Arc<Sender>, texts: T) -> Self {
        Self { sender, texts }
    }
}

impl<T: NotificationTexts + Sync> Notifier for MailNotifier<T> {
    type Error = SendError;

    async fn notify(&self, notification: &Notification) -> Result<(), SendError> {
        let owner = self.sender.owner().clone();
        self.sender
            .send_text_mail(
                owner.clone(),
                &[owner],
                &self.texts.subject(notification),
                &self.texts.body(notification),
            )
            .await
    }
}

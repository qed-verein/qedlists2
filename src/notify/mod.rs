//! Notifying people about problems

mod mail;

pub use mail::{MailNotifier, NotificationTexts};

use crate::interface::MailAddress;
use std::future::Future;
use std::path::PathBuf;
use tracing::error;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Notification {
    /// We got an invalid address from the mailinglist source. The address
    /// will be skipped automatically, but someone should fix that.
    InvalidAddress {
        list: String,
        address: String,
        reason: String,
    },
    /// Some other address (e.g. reply via ident) got messed up and we cannot
    /// send to it.
    SkippedRecipients {
        mail: PathBuf,
        recipients: Vec<MailAddress>,
    },
    /// The SMTP server refused some recipients for good, everyone else got
    /// the mail.
    RefusedRecipients {
        mail: PathBuf,
        /// With the reply of the server.
        recipients: Vec<(MailAddress, String)>,
    },
    /// A mail moved to `failed`.
    GaveUp { mail: PathBuf, reason: String },
    /// A list exists, but cannot be handled until someone fixes it.
    InvalidList { mailbox: String, reason: String },
}

pub trait Notifier {
    type Error: std::error::Error;

    fn notify(
        &self,
        notification: &Notification,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;
}

/// A failing notification cannot be reported any other way.
pub async fn notify_or_log(notifier: &impl Notifier, notification: Notification) {
    if let Err(e) = notifier.notify(&notification).await {
        error!("Could not send notification ({e}): {notification:?}");
    }
}

/// Keeps notifications for tests to look at.
#[cfg(test)]
#[derive(Debug, Default)]
pub struct RecordingNotifier {
    pub sent: std::sync::Mutex<Vec<Notification>>,
}

#[cfg(test)]
impl RecordingNotifier {
    pub fn sent(&self) -> Vec<Notification> {
        self.sent.lock().unwrap().clone()
    }
}

#[cfg(test)]
impl Notifier for RecordingNotifier {
    type Error = std::convert::Infallible;

    async fn notify(&self, notification: &Notification) -> Result<(), Self::Error> {
        self.sent.lock().unwrap().push(notification.clone());
        Ok(())
    }
}

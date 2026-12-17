//! Notifying people about problems

mod mail;

pub use mail::{MailNotifier, NotificationTexts};

use crate::interface::MailAddress;
use sqlx::SqlitePool;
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

/// Invalid addresses that were already reported. Stored in sqlite, so a
/// restart does not report every broken address again.
#[derive(Debug, Clone)]
pub struct ReportedAddresses {
    pool: SqlitePool,
}

impl ReportedAddresses {
    pub async fn open(pool: SqlitePool) -> Result<Self, sqlx::Error> {
        sqlx::query(
            "CREATE TABLE IF NOT EXISTS reported_invalid_addresses (
                address TEXT NOT NULL PRIMARY KEY,
                list TEXT NOT NULL,
                reported_at INTEGER NOT NULL DEFAULT (unixepoch())
            )",
        )
        .execute(&pool)
        .await?;
        Ok(Self { pool })
    }

    pub async fn is_reported(&self, address: &str) -> Result<bool, sqlx::Error> {
        let found: Option<i64> =
            sqlx::query_scalar("SELECT 1 FROM reported_invalid_addresses WHERE address = ?")
                .bind(address)
                .fetch_optional(&self.pool)
                .await?;
        Ok(found.is_some())
    }

    pub async fn mark_reported(&self, address: &str, list: &str) -> Result<(), sqlx::Error> {
        sqlx::query(
            "INSERT OR IGNORE INTO reported_invalid_addresses (address, list) VALUES (?, ?)",
        )
        .bind(address)
        .bind(list)
        .execute(&self.pool)
        .await?;
        Ok(())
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

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn addresses_are_reported_once_across_restarts() {
        let file =
            std::env::temp_dir().join(format!("qedlists2-reported-{}.sqlite", std::process::id()));
        let _ = std::fs::remove_file(&file);
        let open = || async {
            ReportedAddresses::open(crate::state::open(&file).await.unwrap())
                .await
                .unwrap()
        };
        let reported = open().await;
        assert!(!reported.is_reported("b c@d.e").await.unwrap());
        reported.mark_reported("b c@d.e", "a-list").await.unwrap();
        // found again in another list
        reported.mark_reported("b c@d.e", "b-list").await.unwrap();

        let reopened = open().await;
        assert!(reopened.is_reported("b c@d.e").await.unwrap());
        assert!(!reopened.is_reported("other").await.unwrap());
    }
}

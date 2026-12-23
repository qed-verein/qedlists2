use crate::idents::IdentStore;
use crate::retry::{Retries, RetryConfig};
use sqlx::SqlitePool;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use std::path::Path;

mod progress;

pub use progress::{ForwardProgress, Progress, ProgressError};

/// Opens (and creates, if necessary) the sqlite database at `file`. It holds
/// all of our state (originals, retries, reported addresses, progress of
/// forwards) in one database.
/// Each store creates its own tables.
pub async fn open(file: impl AsRef<Path>) -> Result<SqlitePool, sqlx::Error> {
    let options = SqliteConnectOptions::new()
        .filename(file)
        .create_if_missing(true);
    SqlitePoolOptions::new().connect_with(options).await
}

/// All stores in our state database.
#[derive(Debug, Clone)]
pub struct State {
    pub idents: IdentStore,
    pub retries: Retries,
    pub reported: ReportedAddresses,
    pub progress: ForwardProgress,
}

impl State {
    pub async fn open(file: impl AsRef<Path>, retry: RetryConfig) -> Result<Self, sqlx::Error> {
        let pool = open(file).await?;
        Ok(Self {
            idents: IdentStore::with_pool(pool.clone()).await?,
            retries: Retries::open(pool.clone(), retry).await?,
            reported: ReportedAddresses::open(pool.clone()).await?,
            progress: ForwardProgress::open(pool).await?,
        })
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

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn addresses_are_reported_once_across_restarts() {
        let file =
            std::env::temp_dir().join(format!("qedlists2-reported-{}.sqlite", std::process::id()));
        let _ = std::fs::remove_file(&file);
        let open = || async {
            ReportedAddresses::open(super::open(&file).await.unwrap())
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

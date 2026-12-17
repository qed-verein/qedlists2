use crate::idents::IdentStore;
use crate::notify::ReportedAddresses;
use crate::retry::{Retries, RetryConfig};
use sqlx::SqlitePool;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use std::path::Path;

/// Opens (and creates, if necessary) the sqlite database at `file`. It holds
/// all of our state (originals, retries, reported addresses) in one database.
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
}

impl State {
    pub async fn open(file: impl AsRef<Path>, retry: RetryConfig) -> Result<Self, sqlx::Error> {
        let pool = open(file).await?;
        Ok(Self {
            idents: IdentStore::with_pool(pool.clone()).await?,
            retries: Retries::open(pool.clone(), retry).await?,
            reported: ReportedAddresses::open(pool).await?,
        })
    }
}

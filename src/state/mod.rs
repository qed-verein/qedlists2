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

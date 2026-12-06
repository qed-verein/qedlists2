use sqlx::SqlitePool;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use std::path::{Path, PathBuf};

const ALPHABET: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789";
const IDENT_LENGTH: usize = 12;

#[derive(Debug, thiserror::Error)]
pub enum IdentStoreError {
    #[error("Database error: {0}")]
    Sqlx(#[from] sqlx::Error),
    #[error("Path is not valid UTF-8: {0:?}")]
    NonUtf8Path(PathBuf),
}

#[derive(Debug, Clone)]
pub struct IdentStore {
    pool: SqlitePool,
}

impl IdentStore {
    pub async fn open(file: impl AsRef<Path>) -> Result<Self, IdentStoreError> {
        let options = SqliteConnectOptions::new()
            .filename(file)
            .create_if_missing(true);
        Self::with_pool(SqlitePoolOptions::new().connect_with(options).await?).await
    }

    pub async fn with_pool(pool: SqlitePool) -> Result<Self, IdentStoreError> {
        sqlx::query(
            "CREATE TABLE IF NOT EXISTS idents (
                ident TEXT NOT NULL PRIMARY KEY,
                path TEXT NOT NULL UNIQUE
            )",
        )
        .execute(&pool)
        .await?;
        Ok(Self { pool })
    }

    pub async fn ident_for(&self, path: impl AsRef<Path>) -> Result<String, IdentStoreError> {
        let path = path.as_ref();
        let path_str = path
            .to_str()
            .ok_or_else(|| IdentStoreError::NonUtf8Path(path.to_path_buf()))?;
        loop {
            let existing: Option<String> =
                sqlx::query_scalar("SELECT ident FROM idents WHERE path = ?")
                    .bind(path_str)
                    .fetch_optional(&self.pool)
                    .await?;
            if let Some(ident) = existing {
                return Ok(ident);
            }
            let ident = generate_ident();
            let inserted = sqlx::query("INSERT OR IGNORE INTO idents (ident, path) VALUES (?, ?)")
                .bind(&ident)
                .bind(path_str)
                .execute(&self.pool)
                .await?;
            if inserted.rows_affected() == 1 {
                return Ok(ident);
            }
        }
    }

    pub async fn get(&self, ident: &str) -> Result<Option<PathBuf>, IdentStoreError> {
        let path: Option<String> = sqlx::query_scalar("SELECT path FROM idents WHERE ident = ?")
            .bind(ident.to_ascii_lowercase())
            .fetch_optional(&self.pool)
            .await?;
        Ok(path.map(PathBuf::from))
    }

    pub async fn remove(&self, ident: &str) -> Result<Option<PathBuf>, IdentStoreError> {
        let path: Option<String> =
            sqlx::query_scalar("DELETE FROM idents WHERE ident = ? RETURNING path")
                .bind(ident.to_ascii_lowercase())
                .fetch_optional(&self.pool)
                .await?;
        Ok(path.map(PathBuf::from))
    }
}

fn generate_ident() -> String {
    (0..IDENT_LENGTH)
        .map(|_| ALPHABET[rand::random_range(0..ALPHABET.len())] as char)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_file(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("qedlists2-idents-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("idents.sqlite")
    }

    #[tokio::test]
    async fn generates_and_retrieves() {
        let store = IdentStore::open(temp_file("retrieve")).await.unwrap();
        let ident = store.ident_for("/mail/new/1").await.unwrap();
        assert_eq!(ident.len(), IDENT_LENGTH);
        assert!(ident.bytes().all(|b| ALPHABET.contains(&b)));
        assert_eq!(
            store.get(&ident).await.unwrap(),
            Some(PathBuf::from("/mail/new/1"))
        );
        assert_eq!(
            store.get(&ident.to_ascii_uppercase()).await.unwrap(),
            Some(PathBuf::from("/mail/new/1"))
        );
        assert_eq!(store.get("unknown").await.unwrap(), None);
    }

    #[tokio::test]
    async fn same_path_same_ident_different_path_different_ident() {
        let store = IdentStore::open(temp_file("same")).await.unwrap();
        let a = store.ident_for("/mail/new/1").await.unwrap();
        assert_eq!(a, store.ident_for("/mail/new/1").await.unwrap());
        assert_ne!(a, store.ident_for("/mail/new/2").await.unwrap());
    }

    #[tokio::test]
    async fn persists_across_reopen() {
        let file = temp_file("persist");
        let ident = IdentStore::open(&file)
            .await
            .unwrap()
            .ident_for("/mail/new/1")
            .await
            .unwrap();
        let store = IdentStore::open(&file).await.unwrap();
        assert_eq!(
            store.get(&ident).await.unwrap(),
            Some(PathBuf::from("/mail/new/1"))
        );
    }

    #[tokio::test]
    async fn remove_deletes() {
        let store = IdentStore::open(temp_file("remove")).await.unwrap();
        let ident = store.ident_for("/mail/new/1").await.unwrap();
        assert_eq!(
            store.remove(&ident).await.unwrap(),
            Some(PathBuf::from("/mail/new/1"))
        );
        assert_eq!(store.remove(&ident).await.unwrap(), None);
        assert_eq!(store.get(&ident).await.unwrap(), None);
    }
}

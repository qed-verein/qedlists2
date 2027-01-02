use crate::idents::ident::Ident;
use crate::interface::MailAddress;
use crate::logic::{IDENT_LENGTH, StoredOriginal};
use crate::state;
use rand::distr::Distribution;
use sqlx::SqlitePool;
use std::path::Path;

pub mod ident;

const ALPHABET: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789";

#[derive(Debug, thiserror::Error)]
pub enum IdentStoreError {
    #[error("Database error: {0}")]
    Sqlx(#[from] sqlx::Error),
    #[error("Stored address {0:?} is invalid")]
    InvalidAddress(String),
}

impl IdentStoreError {
    /// Whether trying again cannot help: a stored address stays invalid,
    /// while the database may come back.
    pub fn is_permanent(&self) -> bool {
        matches!(self, IdentStoreError::InvalidAddress(_))
    }
}

/// Persistent storage of the idents of originals we can reply to, in a
/// sqlite database. Lookups are case-insensitive.
#[derive(Debug, Clone)]
pub struct IdentStore {
    pool: SqlitePool,
}

impl IdentStore {
    /// Opens (and creates, if necessary) the sqlite database at `file`.
    pub async fn open(file: impl AsRef<Path>) -> Result<Self, sqlx::Error> {
        Self::with_pool(state::open(file).await?).await
    }

    /// Uses an existing pool and makes sure the tables exist.
    pub async fn with_pool(pool: SqlitePool) -> Result<Self, sqlx::Error> {
        sqlx::query(
            "CREATE TABLE IF NOT EXISTS reply_idents (
                ident TEXT NOT NULL PRIMARY KEY,
                list TEXT NOT NULL,
                created_at INTEGER NOT NULL DEFAULT (unixepoch())
            )",
        )
        .execute(&pool)
        .await?;
        sqlx::query(
            "CREATE TABLE IF NOT EXISTS ident_reply_target (
                ident TEXT NOT NULL REFERENCES reply_idents(ident) ON DELETE CASCADE,
                position INTEGER NOT NULL,
                display_name TEXT,
                address TEXT NOT NULL,
                PRIMARY KEY (ident, position)
            )",
        )
        .execute(&pool)
        .await?;
        Ok(Self { pool })
    }

    /// Stores the original and returns its new ident.
    pub async fn store(&self, original: &StoredOriginal) -> Result<Ident, IdentStoreError> {
        let mut tx = self.pool.begin().await?;
        let ident = generate_ident(&mut rand::rng());
        // A duplicate ident triggers a constraint error and is so unlikely that probably something
        // else is broken. The SQL error is considered temporary an retried later on.
        sqlx::query("INSERT OR ABORT INTO reply_idents (ident, list) VALUES (?, ?)")
            .bind(&ident)
            .bind(&original.list)
            .execute(&mut *tx)
            .await?;
        for (position, address) in original.reply_to.iter().enumerate() {
            sqlx::query(
                "INSERT INTO ident_reply_target (ident, position, display_name, address)
                 VALUES (?, ?, ?, ?)",
            )
            .bind(&ident)
            .bind(position as i64)
            .bind(address.display_name())
            .bind(address.address())
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(ident)
    }

    pub async fn remove(&self, ident: &Ident) -> Result<(), IdentStoreError> {
        sqlx::query("DELETE FROM reply_idents WHERE ident = ?")
            .bind(ident)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    #[cfg(test)]
    pub(crate) async fn count(&self) -> i64 {
        sqlx::query_scalar("SELECT COUNT(*) FROM reply_idents")
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }

    pub async fn get(&self, ident: &Ident) -> Result<Option<StoredOriginal>, IdentStoreError> {
        let list: Option<String> =
            sqlx::query_scalar("SELECT list FROM reply_idents WHERE ident = ?")
                .bind(ident)
                .fetch_optional(&self.pool)
                .await?;
        let Some(list) = list else {
            return Ok(None);
        };
        let rows: Vec<(Option<String>, String)> = sqlx::query_as(
            "SELECT display_name, address FROM ident_reply_target WHERE ident = ? ORDER BY position",
        )
        .bind(ident)
        .fetch_all(&self.pool)
        .await?;
        let reply_to = rows
            .into_iter()
            .map(|(name, address)| {
                MailAddress::new(&address)
                    .map(|a| a.set_display_name(name))
                    .map_err(|_| IdentStoreError::InvalidAddress(address))
            })
            .collect::<Result<_, _>>()?;
        Ok(Some(StoredOriginal { list, reply_to }))
    }
}

fn generate_ident(rng: &mut (impl rand::CryptoRng + rand::RngExt)) -> Ident {
    let dist = rand::distr::slice::Choose::new(ALPHABET).unwrap();
    Ident::new(
        &dist
            .sample_iter(rng)
            .take(IDENT_LENGTH)
            .map(|&b| b as char)
            .collect::<String>(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn temp_file(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("qedlists2-idents-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("idents.sqlite")
    }

    fn original() -> StoredOriginal {
        StoredOriginal {
            list: "vorstand@qed-verein.de".into(),
            reply_to: vec![
                MailAddress::with_name("Foo Bär", "foo@example.org").unwrap(),
                MailAddress::new("bar@example.org").unwrap(),
            ],
        }
    }

    #[tokio::test]
    async fn stores_and_retrieves() {
        let store = IdentStore::open(temp_file("retrieve")).await.unwrap();
        let ident = store.store(&original()).await.unwrap();
        assert_eq!(ident.underlying_ref().len(), IDENT_LENGTH);
        assert!(
            ident
                .underlying_ref()
                .bytes()
                .all(|b| ALPHABET.contains(&b))
        );

        let loaded = store.get(&ident).await.unwrap().unwrap();
        assert_eq!(loaded, original());
        assert_eq!(loaded.reply_to[0].display_name(), Some("Foo Bär"));
        assert_eq!(loaded.reply_to[1].display_name(), None);

        let upper = store
            .get(&Ident::new(&ident.underlying_ref().to_ascii_uppercase()))
            .await
            .unwrap();
        assert_eq!(upper, Some(original()));
        assert_eq!(store.get(&Ident::new("unknown")).await.unwrap(), None);
    }

    #[tokio::test]
    async fn removes() {
        let store = IdentStore::open(temp_file("remove")).await.unwrap();
        let ident = store.store(&original()).await.unwrap();
        let other = store.store(&original()).await.unwrap();
        store
            .remove(&Ident::new(&ident.underlying_ref().to_ascii_uppercase()))
            .await
            .unwrap();
        assert_eq!(store.get(&ident).await.unwrap(), None);
        assert!(store.get(&other).await.unwrap().is_some());
        let reply_to: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM ident_reply_target WHERE ident = ?")
                .bind(&ident)
                .fetch_one(&store.pool)
                .await
                .unwrap();
        assert_eq!(reply_to, 0);
    }

    #[tokio::test]
    async fn every_store_gets_its_own_ident() {
        let store = IdentStore::open(temp_file("unique")).await.unwrap();
        let a = store.store(&original()).await.unwrap();
        let b = store.store(&original()).await.unwrap();
        assert_ne!(a, b);
    }

    #[tokio::test]
    async fn persists_across_reopen() {
        let file = temp_file("persist");
        let ident = IdentStore::open(&file)
            .await
            .unwrap()
            .store(&original())
            .await
            .unwrap();
        let store = IdentStore::open(&file).await.unwrap();
        assert_eq!(store.get(&ident).await.unwrap(), Some(original()));
    }
}

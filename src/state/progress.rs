use crate::idents::ident::Ident;
use crate::interface::MailAddress;
use sqlx::SqlitePool;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

/// How far the forward of a mail got before it failed. A forward is sent in
/// batches, so some recipients may already have it. A retry (also one by
/// hand from `failed`) sends only to the others, with the same ident, since
/// the recipients that already got the mail reply to that one.
#[derive(Debug, Clone)]
pub struct ForwardProgress {
    pool: SqlitePool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Progress {
    /// The ident the mail was sent with, if it has one.
    pub ident: Option<Ident>,
    /// The recipients that already got the mail.
    pub sent: Vec<MailAddress>,
}

impl ForwardProgress {
    pub async fn open(pool: SqlitePool) -> Result<Self, sqlx::Error> {
        sqlx::query(
            "CREATE TABLE IF NOT EXISTS forward_progress (
                path BLOB NOT NULL PRIMARY KEY,
                ident TEXT
            )",
        )
        .execute(&pool)
        .await?;
        sqlx::query(
            "CREATE TABLE IF NOT EXISTS forward_progress_sent (
                path BLOB NOT NULL,
                recipient TEXT NOT NULL,
                PRIMARY KEY (path, recipient)
            )",
        )
        .execute(&pool)
        .await?;
        Ok(Self { pool })
    }

    /// The progress of the mail at `path` (in `new`), if an earlier try got
    /// that far.
    pub async fn get(&self, path: &Path) -> Result<Option<Progress>, ProgressError> {
        let ident: Option<(Option<Ident>,)> =
            sqlx::query_as("SELECT ident FROM forward_progress WHERE path = ?")
                .bind(bytes(path))
                .fetch_optional(&self.pool)
                .await?;
        let Some((ident,)) = ident else {
            return Ok(None);
        };
        let sent: Vec<(String,)> = sqlx::query_as(
            "SELECT recipient FROM forward_progress_sent WHERE path = ? ORDER BY recipient",
        )
        .bind(bytes(path))
        .fetch_all(&self.pool)
        .await?;
        let sent = sent
            .into_iter()
            .map(|(recipient,)| {
                MailAddress::new(&recipient).map_err(|_| ProgressError::InvalidAddress(recipient))
            })
            .collect::<Result<_, _>>()?;
        Ok(Some(Progress { ident, sent }))
    }

    /// Adds `sent` to the recipients that already got the mail at `path`.
    pub async fn record(
        &self,
        path: &Path,
        ident: Option<&Ident>,
        sent: &[MailAddress],
    ) -> Result<(), sqlx::Error> {
        let mut transaction = self.pool.begin().await?;
        sqlx::query("INSERT OR REPLACE INTO forward_progress (path, ident) VALUES (?, ?)")
            .bind(bytes(path))
            .bind(ident)
            .execute(&mut *transaction)
            .await?;
        for recipient in sent {
            sqlx::query(
                "INSERT OR IGNORE INTO forward_progress_sent (path, recipient) VALUES (?, ?)",
            )
            .bind(bytes(path))
            .bind(recipient.address().to_lowercase())
            .execute(&mut *transaction)
            .await?;
        }
        transaction.commit().await
    }

    /// The mail was sent to everyone.
    pub async fn forget(&self, path: &Path) -> Result<(), sqlx::Error> {
        let mut transaction = self.pool.begin().await?;
        for query in [
            "DELETE FROM forward_progress WHERE path = ?",
            "DELETE FROM forward_progress_sent WHERE path = ?",
        ] {
            sqlx::query(query)
                .bind(bytes(path))
                .execute(&mut *transaction)
                .await?;
        }
        transaction.commit().await
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ProgressError {
    #[error("Database error: {0}")]
    Sqlx(#[from] sqlx::Error),
    #[error("Stored recipient {0:?} is invalid")]
    InvalidAddress(String),
}

impl ProgressError {
    /// Whether trying again cannot help: a stored address stays invalid,
    /// while the database may come back.
    pub fn is_permanent(&self) -> bool {
        matches!(self, ProgressError::InvalidAddress(_))
    }
}

fn bytes(path: &Path) -> &[u8] {
    path.as_os_str().as_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn addr(address: &str) -> MailAddress {
        MailAddress::new(address).unwrap()
    }

    #[tokio::test]
    async fn progress_adds_up_until_it_is_forgotten() {
        let file =
            std::env::temp_dir().join(format!("qedlists2-progress-{}.sqlite", std::process::id()));
        let _ = std::fs::remove_file(&file);
        let progress = ForwardProgress::open(super::super::open(&file).await.unwrap())
            .await
            .unwrap();
        let path = Path::new("/maildir/vorstand/new/1");
        assert_eq!(progress.get(path).await.unwrap(), None);

        let ident = Ident::new("abc");
        progress
            .record(path, Some(&ident), &[addr("A@example.org")])
            .await
            .unwrap();
        progress
            .record(
                path,
                Some(&ident),
                &[addr("a@example.org"), addr("b@example.org")],
            )
            .await
            .unwrap();
        let got = progress.get(path).await.unwrap().unwrap();
        assert_eq!(got.ident, Some(ident));
        assert_eq!(got.sent, [addr("a@example.org"), addr("b@example.org")]);
        assert_eq!(progress.get(Path::new("/other")).await.unwrap(), None);

        progress.forget(path).await.unwrap();
        assert_eq!(progress.get(path).await.unwrap(), None);
    }
}

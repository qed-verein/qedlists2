//! Retrying mails that failed with a temporary error. Without bounds, an
//! error that does not go away would be retried forever, and every newly
//! arriving mail would trigger another try of all failed ones.

use sqlx::SqlitePool;
use std::fs::Metadata;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetryConfig {
    /// Doubled after each further failure, up to `max_delay`: short hiccups
    /// (relay restarting) are bridged quickly, while a longer outage is not
    /// hammered and does not flood the log.
    pub first_delay: Duration,
    pub max_delay: Duration,
    /// Mails that still fail this long after they arrived are given up, like
    /// postfix gives up on mails in its queue after `maximal_queue_lifetime`.
    pub max_age: Duration,
}

impl Default for RetryConfig {
    fn default() -> Self {
        Self {
            first_delay: Duration::from_secs(60),
            max_delay: Duration::from_secs(60 * 60),
            max_age: Duration::from_secs(3 * 24 * 60 * 60),
        }
    }
}

impl RetryConfig {
    fn delay(&self, failures: u32) -> Duration {
        let factor = 1u32
            .checked_shl(failures.saturating_sub(1))
            .unwrap_or(u32::MAX);
        self.first_delay.saturating_mul(factor).min(self.max_delay)
    }

    pub fn is_expired(&self, received: SystemTime, now: SystemTime) -> bool {
        now.duration_since(received)
            .is_ok_and(|age| age > self.max_age)
    }
}

#[derive(Debug, Clone)]
pub struct Retries {
    pool: SqlitePool,
    config: RetryConfig,
}

impl Retries {
    pub async fn open(pool: SqlitePool, config: RetryConfig) -> Result<Self, sqlx::Error> {
        sqlx::query(
            "CREATE TABLE IF NOT EXISTS retries (
                path BLOB NOT NULL PRIMARY KEY,
                mailbox BLOB NOT NULL,
                failures INTEGER NOT NULL,
                next_try INTEGER NOT NULL
            )",
        )
        .execute(&pool)
        .await?;
        Ok(Self { pool, config })
    }

    pub fn is_expired(&self, received: SystemTime, now: SystemTime) -> bool {
        self.config.is_expired(received, now)
    }

    pub async fn due(
        &self,
        mailbox: &Path,
        waiting: Vec<PathBuf>,
        now: SystemTime,
    ) -> Result<Vec<PathBuf>, sqlx::Error> {
        let rows: Vec<(Vec<u8>, i64)> =
            sqlx::query_as("SELECT path, next_try FROM retries WHERE mailbox = ?")
                .bind(bytes(mailbox))
                .fetch_all(&self.pool)
                .await?;
        let now = unix_secs(now);
        let mut not_due = vec![];
        for (path, next_try) in rows {
            let path = PathBuf::from(std::ffi::OsString::from_vec(path));
            if !waiting.contains(&path) {
                // Sent or moved away by hand, so entries don't pile up.
                self.forget(&path).await?;
            } else if next_try > now {
                not_due.push(path);
            }
        }
        Ok(waiting
            .into_iter()
            .filter(|path| !not_due.contains(path))
            .collect())
    }

    /// Report failure and get delay to next try
    pub async fn failed(
        &self,
        mailbox: &Path,
        path: &Path,
        now: SystemTime,
    ) -> Result<Duration, sqlx::Error> {
        let failures: Option<i64> =
            sqlx::query_scalar("SELECT failures FROM retries WHERE path = ?")
                .bind(bytes(path))
                .fetch_optional(&self.pool)
                .await?;
        let failures = failures.unwrap_or(0).saturating_add(1);
        let delay = self
            .config
            .delay(u32::try_from(failures).unwrap_or(u32::MAX));
        let next_try = unix_secs(now).saturating_add(delay.as_secs() as i64);
        sqlx::query(
            "INSERT INTO retries (path, mailbox, failures, next_try) VALUES (?, ?, ?, ?)
             ON CONFLICT (path) DO UPDATE SET failures = excluded.failures,
                                              next_try = excluded.next_try",
        )
        .bind(bytes(path))
        .bind(bytes(mailbox))
        .bind(failures)
        .bind(next_try)
        .execute(&self.pool)
        .await?;
        Ok(delay)
    }

    pub async fn forget(&self, path: &Path) -> Result<(), sqlx::Error> {
        sqlx::query("DELETE FROM retries WHERE path = ?")
            .bind(bytes(path))
            .execute(&self.pool)
            .await?;
        Ok(())
    }
}

fn bytes(path: &Path) -> &[u8] {
    path.as_os_str().as_bytes()
}

fn unix_secs(time: SystemTime) -> i64 {
    time.duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs() as i64)
}

/// When the mail arrived in `new`: the ctime (last status change) of the
/// file. A rename updates it on Linux (ext4, XFS, btrfs, ...), so this is the
/// moment dovecot moved the mail from `tmp` to `new`, or the moment someone
/// moved it back to `new` by hand to try again. The mtime would not work for
/// the latter: `mv` keeps it, so a mail moved back from `failed` would be too
/// old at its first temporary error.
pub fn arrival(metadata: &Metadata) -> SystemTime {
    let since_epoch = Duration::new(
        metadata.ctime().max(0).unsigned_abs(),
        metadata.ctime_nsec().clamp(0, 999_999_999) as u32,
    );
    UNIX_EPOCH + since_epoch
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::sqlite::SqlitePoolOptions;

    const FIRST_DELAY: Duration = Duration::from_secs(60);

    /// One connection, since every connection to `:memory:` has its own database.
    async fn retries() -> Retries {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        Retries::open(pool, RetryConfig::default()).await.unwrap()
    }

    #[test]
    fn delay_doubles_up_to_a_maximum() {
        let config = RetryConfig::default();
        let minutes = |failures| config.delay(failures).as_secs() / 60;
        assert_eq!(
            [1, 2, 3, 4, 5, 6, 7, 100].map(minutes),
            [1, 2, 4, 8, 16, 32, 60, 60]
        );

        let config = RetryConfig {
            first_delay: Duration::from_secs(10),
            max_delay: Duration::from_secs(30),
            ..RetryConfig::default()
        };
        let seconds = |failures| config.delay(failures).as_secs();
        assert_eq!([1, 2, 3, 4].map(seconds), [10, 20, 30, 30]);
    }

    #[tokio::test]
    async fn failed_mails_wait() {
        let retries = retries().await;
        let mailbox = Path::new("m/new");
        let a = PathBuf::from("m/new/a");
        let b = PathBuf::from("m/new/b");
        let both = || vec![a.clone(), b.clone()];
        let now = SystemTime::now();
        assert_eq!(retries.due(mailbox, both(), now).await.unwrap(), both());

        assert_eq!(retries.failed(mailbox, &a, now).await.unwrap(), FIRST_DELAY);
        assert_eq!(
            retries.due(mailbox, both(), now).await.unwrap(),
            std::slice::from_ref(&b)
        );
        let later = now + FIRST_DELAY;
        assert_eq!(retries.due(mailbox, both(), later).await.unwrap(), both());

        assert_eq!(
            retries.failed(mailbox, &a, later).await.unwrap(),
            2 * FIRST_DELAY
        );
        let not_yet = later + FIRST_DELAY;
        assert_eq!(
            retries.due(mailbox, both(), not_yet).await.unwrap(),
            std::slice::from_ref(&b)
        );

        retries.forget(&a).await.unwrap();
        assert_eq!(retries.due(mailbox, both(), later).await.unwrap(), both());
    }

    #[tokio::test]
    async fn mails_that_are_gone_are_forgotten() {
        let retries = retries().await;
        let mailbox = Path::new("m/new");
        let other = Path::new("other/new");
        let a = PathBuf::from("m/new/a");
        let c = PathBuf::from("other/new/c");
        let now = SystemTime::now();
        retries.failed(mailbox, &a, now).await.unwrap();
        retries.failed(other, &c, now).await.unwrap();

        // `a` was moved away by hand and comes back later
        retries.due(mailbox, vec![], now).await.unwrap();
        assert_eq!(
            retries.due(mailbox, vec![a.clone()], now).await.unwrap(),
            [a]
        );
        // mails of other mailboxes are kept
        assert!(retries.due(other, vec![c], now).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn retries_survive_a_restart() {
        let file = std::env::temp_dir().join(format!(
            "qedlists2-retry-restart-{}.sqlite",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&file);
        let open = || async {
            let pool = crate::state::open(&file).await.unwrap();
            Retries::open(pool, RetryConfig::default()).await.unwrap()
        };
        let mailbox = Path::new("m/new");
        let a = PathBuf::from("m/new/a");
        let now = SystemTime::now();
        open().await.failed(mailbox, &a, now).await.unwrap();
        let reopened = open().await;
        assert!(
            reopened
                .due(mailbox, vec![a.clone()], now)
                .await
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            reopened.failed(mailbox, &a, now).await.unwrap(),
            2 * FIRST_DELAY
        );
    }

    #[test]
    fn moving_a_mail_back_resets_its_arrival() {
        let dir = std::env::temp_dir().join(format!("qedlists2-retry-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let failed = dir.join("failed");
        let file = std::fs::File::create(&failed).unwrap();
        // like a mail delivered long ago, `mv` keeps this
        let config = RetryConfig::default();
        let long_ago = SystemTime::now() - 2 * config.max_age;
        file.set_modified(long_ago).unwrap();
        drop(file);

        let before = SystemTime::now() - Duration::from_secs(1);
        let new = dir.join("new");
        std::fs::rename(&failed, &new).unwrap();
        let metadata = std::fs::metadata(&new).unwrap();
        assert_eq!(metadata.modified().unwrap(), long_ago);
        assert!(arrival(&metadata) >= before);
        assert!(!config.is_expired(arrival(&metadata), SystemTime::now()));
    }

    #[test]
    fn mails_expire_after_max_age() {
        let max_age = Duration::from_secs(60 * 60);
        let config = RetryConfig {
            max_age,
            ..RetryConfig::default()
        };
        let received = SystemTime::now();
        assert!(!config.is_expired(received, received + max_age));
        assert!(config.is_expired(received, received + max_age + Duration::from_secs(1)));
        // clock went backwards
        assert!(!config.is_expired(received + max_age * 2, received));
    }
}

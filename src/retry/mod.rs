//! Retrying mails that failed with a temporary error. Without bounds, an
//! error that does not go away would be retried forever, and every newly
//! arriving mail would trigger another try of all failed ones.

use std::collections::HashMap;
use std::fs::Metadata;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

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

/// Only kept in memory: after a restart everything is tried once more, which
/// is fine, while the maximum age survives restarts (see [`arrival`]).
#[derive(Debug, Default)]
pub struct Retries {
    config: RetryConfig,
    pending: HashMap<PathBuf, Retry>,
}

#[derive(Debug)]
struct Retry {
    failures: u32,
    next: Instant,
}

impl Retries {
    pub fn new(config: RetryConfig) -> Self {
        Self {
            config,
            pending: HashMap::new(),
        }
    }

    pub fn is_expired(&self, received: SystemTime, now: SystemTime) -> bool {
        self.config.is_expired(received, now)
    }

    pub fn is_due(&self, path: &Path, now: Instant) -> bool {
        self.pending.get(path).is_none_or(|retry| retry.next <= now)
    }

    /// Returns the delay until the next try.
    pub fn failed(&mut self, path: &Path, now: Instant) -> Duration {
        let retry = self.pending.entry(path.to_path_buf()).or_insert(Retry {
            failures: 0,
            next: now,
        });
        retry.failures += 1;
        let delay = self.config.delay(retry.failures);
        retry.next = now + delay;
        delay
    }

    pub fn forget(&mut self, path: &Path) {
        self.pending.remove(path);
    }

    /// Mails can leave `new` without us handling them (e.g. moved by hand), so
    /// this keeps their entries from piling up.
    pub fn retain(&mut self, waiting: &[PathBuf]) {
        self.pending.retain(|path, _| waiting.contains(path));
    }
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

    const FIRST_DELAY: Duration = Duration::from_secs(60);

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

    #[test]
    fn failed_mails_wait() {
        let mut retries = Retries::default();
        let a = Path::new("new/a");
        let b = Path::new("new/b");
        let now = Instant::now();
        assert!(retries.is_due(a, now));

        assert_eq!(retries.failed(a, now), FIRST_DELAY);
        assert!(!retries.is_due(a, now));
        assert!(retries.is_due(b, now));
        assert!(retries.is_due(a, now + FIRST_DELAY));

        let later = now + FIRST_DELAY;
        assert_eq!(retries.failed(a, later), 2 * FIRST_DELAY);
        assert!(!retries.is_due(a, later + FIRST_DELAY));

        retries.forget(a);
        assert!(retries.is_due(a, later));
    }

    #[test]
    fn retain_forgets_mails_that_are_gone() {
        let mut retries = Retries::default();
        let now = Instant::now();
        retries.failed(Path::new("new/a"), now);
        retries.failed(Path::new("new/b"), now);
        retries.retain(&[PathBuf::from("new/b")]);
        assert!(retries.is_due(Path::new("new/a"), now));
        assert!(!retries.is_due(Path::new("new/b"), now));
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

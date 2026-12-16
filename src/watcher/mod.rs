use inotify::{EventMask, Inotify, StreamExt, WatchDescriptor, WatchMask, Watches};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use tokio::sync::mpsc::Sender;
use tracing::warn;

use crate::scanner::MailFolder;

/// thingy that handles notify and runs the scanner on changes
/// should probably handle debouncing, could also just trigger a scan regularly?
/// to handle downtimes we should either trigger a scan on spawn or maybe even just trigger a scan every n minutes?
pub struct Watcher {
    inotify: Inotify,
    sender: Sender<usize>,
    id: usize,
}

impl Watcher {
    /// Sends `id` to `sender` whenever a mail arrives in `watch_dir`.
    pub fn new(watch_dir: PathBuf, sender: Sender<usize>, id: usize) -> std::io::Result<Self> {
        let inotify = inotify::Inotify::init()?;
        inotify.watches().add(watch_dir, WatchMask::MOVED_TO)?;
        Ok(Self {
            inotify,
            sender,
            id,
        })
    }

    pub async fn run(self) {
        let mut buffer = [0; 4096];
        let mut stream = self
            .inotify
            .into_event_stream(&mut buffer)
            .expect("failed to init inotify");
        while let Some(_event_or_error) = stream.next().await {
            if self.sender.send(self.id).await.is_err() {
                break;
            }
        }
    }
}

/// Finds the mailboxes (`<root>/<name>/new`) in a folder, including those that
/// are created later, and sends the `name` of each one that has a `new` folder.
///
/// Names are sent again when a mailbox was already known, so receivers have to
/// handle duplicates.
pub struct MailboxWatcher {
    inotify: Inotify,
    watches: Watches,
    root: PathBuf,
    root_wd: WatchDescriptor,
    sender: Sender<String>,
}

impl MailboxWatcher {
    pub fn new(root: PathBuf, sender: Sender<String>) -> std::io::Result<Self> {
        let inotify = Inotify::init()?;
        let mut watches = inotify.watches();
        let root_wd = watches.add(&root, WatchMask::CREATE | WatchMask::MOVED_TO)?;
        Ok(Self {
            inotify,
            watches,
            root,
            root_wd,
            sender,
        })
    }

    /// Watches the mailbox directory for a `new` folder showing up. Returns
    /// whether it already has one.
    fn watch_mailbox(
        watches: &mut Watches,
        root: &Path,
        name: &str,
        mailboxes: &mut HashMap<WatchDescriptor, String>,
    ) -> bool {
        let dir = root.join(name);
        match watches.add(&dir, WatchMask::CREATE | WatchMask::MOVED_TO) {
            Ok(wd) => {
                mailboxes.insert(wd, name.to_string());
            }
            Err(e) => {
                warn!("Could not watch {dir:?}: {e}");
                return false;
            }
        }
        dir.join(MailFolder::New).is_dir()
    }

    pub async fn run(mut self) {
        let mut mailboxes = HashMap::new();
        let mut buffer = [0; 4096];
        let mut stream = self
            .inotify
            .into_event_stream(&mut buffer)
            .expect("failed to init inotify");

        // The root is already watched, so nothing is missed between listing and watching.
        let existing = match std::fs::read_dir(&self.root) {
            Ok(entries) => entries,
            Err(e) => {
                warn!("Could not list {:?}: {e}", self.root);
                return;
            }
        };
        for entry in existing.flatten() {
            let Some(name) = mailbox_name(&entry.file_name(), entry.path().is_dir()) else {
                continue;
            };
            if Self::watch_mailbox(&mut self.watches, &self.root, &name, &mut mailboxes)
                && self.sender.send(name).await.is_err()
            {
                return;
            }
        }

        while let Some(event) = stream.next().await {
            let Ok(event) = event else { continue };
            let Some(event_name) = event.name else {
                continue;
            };
            let found = if event.wd == self.root_wd {
                let is_dir = event.mask.contains(EventMask::ISDIR);
                mailbox_name(&event_name, is_dir).filter(|name| {
                    Self::watch_mailbox(&mut self.watches, &self.root, name, &mut mailboxes)
                })
            } else {
                mailboxes
                    .get(&event.wd)
                    .filter(|_| event_name == "new")
                    .cloned()
            };
            if let Some(name) = found
                && self.sender.send(name).await.is_err()
            {
                return;
            }
        }
    }
}

/// The name of a mailbox directory, or `None` for anything else (e.g. hidden entries).
fn mailbox_name(file_name: &std::ffi::OsStr, is_dir: bool) -> Option<String> {
    let name = file_name.to_str()?;
    (is_dir && !name.starts_with('.')).then(|| name.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use tokio::sync::mpsc::{Receiver, channel};
    use tokio::time::timeout;

    async fn next(receiver: &mut Receiver<String>) -> Option<String> {
        timeout(Duration::from_millis(500), receiver.recv())
            .await
            .ok()
            .flatten()
    }

    #[tokio::test]
    async fn finds_existing_and_new_mailboxes() {
        let root = std::env::temp_dir().join(format!("qedlists2-mailboxes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("existing/new")).unwrap();
        std::fs::create_dir_all(root.join("without-new")).unwrap();
        std::fs::create_dir_all(root.join(".hidden/new")).unwrap();
        std::fs::write(root.join("file"), "").unwrap();

        let (sender, mut receiver) = channel(16);
        tokio::spawn(MailboxWatcher::new(root.clone(), sender).unwrap().run());
        assert_eq!(next(&mut receiver).await.as_deref(), Some("existing"));
        assert_eq!(next(&mut receiver).await, None);

        // `new` created after the mailbox
        std::fs::create_dir_all(root.join("late")).unwrap();
        assert_eq!(next(&mut receiver).await, None);
        std::fs::create_dir(root.join("late/new")).unwrap();
        assert_eq!(next(&mut receiver).await.as_deref(), Some("late"));

        // `new` created for an already existing directory
        std::fs::create_dir(root.join("without-new/new")).unwrap();
        assert_eq!(next(&mut receiver).await.as_deref(), Some("without-new"));

        // everything at once
        std::fs::create_dir_all(root.join("complete/new")).unwrap();
        assert_eq!(next(&mut receiver).await.as_deref(), Some("complete"));
    }
}

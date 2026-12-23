use inotify::{EventMask, Inotify, StreamExt, WatchDescriptor, WatchMask, Watches};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc::Sender;
use tracing::warn;

use crate::scanner::MailFolder;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WatchEvent {
    /// A mailbox (`<root>/<name>/new`) exists. Also sent again for known
    /// mailboxes, so receivers have to handle duplicates.
    MailboxFound(String),
    /// A mail arrived in the folder watched with this id, see [`MailFolders`].
    MailArrived(usize),
}

type FolderIds = Arc<Mutex<HashMap<WatchDescriptor, usize>>>;

/// Watches a maildir root for mailboxes and the mail folders added via
/// [`MailFolders`]. Everything shares one inotify instance: their number is
/// limited per user (often to 128), watches are not.
pub struct MaildirWatcher {
    inotify: Inotify,
    watches: Watches,
    root: PathBuf,
    root_wd: WatchDescriptor,
    folder_ids: FolderIds,
    sender: Sender<WatchEvent>,
}

/// Adds mail folders to a running [`MaildirWatcher`].
pub struct MailFolders {
    watches: Watches,
    ids: FolderIds,
}

impl MailFolders {
    /// Reports mails moved into `folder` as [`WatchEvent::MailArrived`] with `id`.
    pub fn watch(&mut self, folder: &Path, id: usize) -> std::io::Result<()> {
        let wd = self.watches.add(folder, WatchMask::MOVED_TO)?;
        self.ids.lock().unwrap().insert(wd, id);
        Ok(())
    }
}

impl MaildirWatcher {
    pub fn new(root: PathBuf, sender: Sender<WatchEvent>) -> std::io::Result<(Self, MailFolders)> {
        let inotify = Inotify::init()?;
        let mut watches = inotify.watches();
        let root_wd = watches.add(&root, WatchMask::CREATE | WatchMask::MOVED_TO)?;
        let folder_ids = FolderIds::default();
        let folders = MailFolders {
            watches: watches.clone(),
            ids: folder_ids.clone(),
        };
        let watcher = Self {
            inotify,
            watches,
            root,
            root_wd,
            folder_ids,
            sender,
        };
        Ok((watcher, folders))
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
                && self
                    .sender
                    .send(WatchEvent::MailboxFound(name))
                    .await
                    .is_err()
            {
                return;
            }
        }

        while let Some(event) = stream.next().await {
            let Ok(event) = event else { continue };
            let folder_id = self.folder_ids.lock().unwrap().get(&event.wd).copied();
            let found = if let Some(id) = folder_id {
                Some(WatchEvent::MailArrived(id))
            } else if let Some(event_name) = event.name {
                if event.wd == self.root_wd {
                    let is_dir = event.mask.contains(EventMask::ISDIR);
                    mailbox_name(&event_name, is_dir).filter(|name| {
                        Self::watch_mailbox(&mut self.watches, &self.root, name, &mut mailboxes)
                    })
                } else {
                    mailboxes
                        .get(&event.wd)
                        .filter(|_| event_name == "new")
                        .cloned()
                }
                .map(WatchEvent::MailboxFound)
            } else {
                None
            };
            if let Some(found) = found
                && self.sender.send(found).await.is_err()
            {
                return;
            }
        }
    }
}

/// The mailboxes in `root` that have a `new` folder. Inotify can lose
/// events (e.g. when its queue overflows), so this finds mailboxes the
/// watcher never reported.
pub async fn list_mailboxes(root: &Path) -> std::io::Result<Vec<String>> {
    let mut entries = tokio::fs::read_dir(root).await?;
    let mut names = vec![];
    while let Some(entry) = entries.next_entry().await? {
        let is_dir = entry.file_type().await.is_ok_and(|kind| kind.is_dir());
        if let Some(name) = mailbox_name(&entry.file_name(), is_dir)
            && tokio::fs::metadata(entry.path().join(MailFolder::New))
                .await
                .is_ok_and(|metadata| metadata.is_dir())
        {
            names.push(name);
        }
    }
    Ok(names)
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

    async fn next(receiver: &mut Receiver<WatchEvent>) -> Option<WatchEvent> {
        timeout(Duration::from_millis(500), receiver.recv())
            .await
            .ok()
            .flatten()
    }

    fn found(name: &str) -> Option<WatchEvent> {
        Some(WatchEvent::MailboxFound(name.into()))
    }

    fn temp_root(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("qedlists2-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        root
    }

    #[tokio::test]
    async fn finds_existing_and_new_mailboxes() {
        let root = temp_root("mailboxes");
        std::fs::create_dir_all(root.join("existing/new")).unwrap();
        std::fs::create_dir_all(root.join("without-new")).unwrap();
        std::fs::create_dir_all(root.join(".hidden/new")).unwrap();
        std::fs::write(root.join("file"), "").unwrap();

        let (sender, mut receiver) = channel(16);
        let (watcher, _) = MaildirWatcher::new(root.clone(), sender).unwrap();
        tokio::spawn(watcher.run());
        assert_eq!(next(&mut receiver).await, found("existing"));
        assert_eq!(next(&mut receiver).await, None);

        // `new` created after the mailbox
        std::fs::create_dir_all(root.join("late")).unwrap();
        assert_eq!(next(&mut receiver).await, None);
        std::fs::create_dir(root.join("late/new")).unwrap();
        assert_eq!(next(&mut receiver).await, found("late"));

        // `new` created for an already existing directory
        std::fs::create_dir(root.join("without-new/new")).unwrap();
        assert_eq!(next(&mut receiver).await, found("without-new"));

        // everything at once
        std::fs::create_dir_all(root.join("complete/new")).unwrap();
        assert_eq!(next(&mut receiver).await, found("complete"));
    }

    #[tokio::test]
    async fn reports_mails_in_many_mailboxes() {
        let root = temp_root("many-mailboxes");
        // more than the usual limit of inotify instances per user
        let count = 200;
        for i in 0..count {
            std::fs::create_dir_all(root.join(i.to_string()).join("new")).unwrap();
        }

        let (sender, mut receiver) = channel(count + 16);
        let (watcher, mut folders) = MaildirWatcher::new(root.clone(), sender).unwrap();
        tokio::spawn(watcher.run());
        for _ in 0..count {
            assert!(matches!(
                next(&mut receiver).await,
                Some(WatchEvent::MailboxFound(_))
            ));
        }
        for i in 0..count {
            folders
                .watch(&root.join(i.to_string()).join("new"), i)
                .unwrap();
        }

        for i in [0, count - 1] {
            let tmp = root.join(format!("mail-{i}"));
            std::fs::write(&tmp, "mail").unwrap();
            std::fs::rename(&tmp, root.join(i.to_string()).join("new/mail")).unwrap();
            assert_eq!(next(&mut receiver).await, Some(WatchEvent::MailArrived(i)));
        }
        // created directly instead of moved, so maybe not complete yet
        std::fs::write(root.join("0/new/written"), "mail").unwrap();
        assert_eq!(next(&mut receiver).await, None);
    }
}

use std::io;
use std::path::{Path, PathBuf};

/// Possible subfolders of the mail directory we want to consider
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum MailFolder {
    New,
    Cur,
    Hold,
    Rejected,
    Failed,
}

impl AsRef<Path> for MailFolder {
    fn as_ref(&self) -> &Path {
        Path::new(match self {
            MailFolder::New => "new",
            MailFolder::Cur => "cur",
            MailFolder::Hold => "hold",
            MailFolder::Rejected => "rejected",
            MailFolder::Failed => "failed",
        })
    }
}

/// Lists the mails in a maildir folder (e.g. `new`), oldest name first.
// todo: consider switching to Stream as return type
pub async fn scan(folder: impl AsRef<Path>) -> io::Result<Vec<PathBuf>> {
    let mut result = vec![];
    let mut dir = tokio::fs::read_dir(folder).await?;
    while let Some(entry) = dir.next_entry().await? {
        if entry.file_type().await?.is_file() {
            result.push(entry.path());
        }
    }
    result.sort();
    Ok(result)
}

/// Separates the unique name of a mail in a maildir from its info (flags).
const INFO_SEPARATOR: char = ':';
/// Info of a mail without any flags (version 2 of the info format).
const EMPTY_INFO: &str = "2,";

/// Moves a mail from `<mailbox>/new` into the folder `<mailbox>/<folder>` and
/// creates that folder if necessary.
pub async fn move_to(path: &Path, folder: MailFolder) -> io::Result<PathBuf> {
    let not_in_maildir = || io::Error::new(io::ErrorKind::InvalidInput, "mail is not in a maildir");
    let mailbox = path
        .parent()
        .and_then(Path::parent)
        .ok_or_else(not_in_maildir)?;
    let target_dir = mailbox.join(folder);
    tokio::fs::create_dir_all(&target_dir).await?;
    let mut name = path.file_name().ok_or_else(not_in_maildir)?.to_os_string();
    if folder == MailFolder::Cur && !name.to_string_lossy().contains(INFO_SEPARATOR) {
        name.push(format!("{INFO_SEPARATOR}{EMPTY_INFO}"));
    }
    let target = target_dir.join(name);
    tokio::fs::rename(path, &target).await?;
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn scans_and_moves() {
        let mailbox =
            std::env::temp_dir().join(format!("qedlists2-scanner-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&mailbox);
        std::fs::create_dir_all(mailbox.join(MailFolder::New)).unwrap();
        std::fs::write(mailbox.join(MailFolder::New).join("b"), "b").unwrap();
        std::fs::write(mailbox.join(MailFolder::New).join("a"), "a").unwrap();

        let mails = scan(mailbox.join(MailFolder::New)).await.unwrap();
        assert_eq!(
            mails,
            [
                mailbox.join(MailFolder::New).join("a"),
                mailbox.join(MailFolder::New).join("b")
            ]
        );

        let target = move_to(&mails[0], MailFolder::Hold).await.unwrap();
        assert_eq!(target, mailbox.join(MailFolder::Hold).join("a"));
        assert_eq!(
            scan(mailbox.join(MailFolder::New)).await.unwrap(),
            [mailbox.join(MailFolder::New).join("b")]
        );
        assert!(scan(mailbox.join("missing")).await.is_err());
    }

    #[tokio::test]
    async fn adds_info_when_moving_to_cur() {
        let mailbox =
            std::env::temp_dir().join(format!("qedlists2-scanner-cur-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&mailbox);
        std::fs::create_dir_all(mailbox.join(MailFolder::New)).unwrap();
        std::fs::write(mailbox.join(MailFolder::New).join("a"), "a").unwrap();
        std::fs::write(mailbox.join(MailFolder::New).join("b:2,S"), "b").unwrap();

        let target = move_to(&mailbox.join(MailFolder::New).join("a"), MailFolder::Cur)
            .await
            .unwrap();
        assert_eq!(target, mailbox.join(MailFolder::Cur).join("a:2,"));
        assert!(target.exists());
        // already has an info
        let target = move_to(
            &mailbox.join(MailFolder::New).join("b:2,S"),
            MailFolder::Cur,
        )
        .await
        .unwrap();
        assert_eq!(target, mailbox.join(MailFolder::Cur).join("b:2,S"));
    }
}

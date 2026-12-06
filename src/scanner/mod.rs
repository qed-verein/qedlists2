use std::io;
use std::path::{Path, PathBuf};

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

/// Moves a mail from `<mailbox>/new` into the folder `<mailbox>/<folder>` and
/// creates that folder if necessary.
pub async fn move_to(path: &Path, folder: &str) -> io::Result<PathBuf> {
    let not_in_maildir = || io::Error::new(io::ErrorKind::InvalidInput, "mail is not in a maildir");
    let mailbox = path
        .parent()
        .and_then(Path::parent)
        .ok_or_else(not_in_maildir)?;
    let target_dir = mailbox.join(folder);
    tokio::fs::create_dir_all(&target_dir).await?;
    let target = target_dir.join(path.file_name().ok_or_else(not_in_maildir)?);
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
        std::fs::create_dir_all(mailbox.join("new")).unwrap();
        std::fs::write(mailbox.join("new/b"), "b").unwrap();
        std::fs::write(mailbox.join("new/a"), "a").unwrap();

        let mails = scan(mailbox.join("new")).await.unwrap();
        assert_eq!(mails, [mailbox.join("new/a"), mailbox.join("new/b")]);

        let target = move_to(&mails[0], "hold").await.unwrap();
        assert_eq!(target, mailbox.join("hold/a"));
        assert_eq!(
            scan(mailbox.join("new")).await.unwrap(),
            [mailbox.join("new/b")]
        );
        assert!(scan(mailbox.join("missing")).await.is_err());
    }
}

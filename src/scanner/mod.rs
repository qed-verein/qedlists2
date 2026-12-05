use std::path::PathBuf;

// todo: switch to taking AsRef<Path>
// todo: consider switching to Stream as return type
// todo: remove unwrap
pub async fn scan(path: PathBuf) -> Vec<PathBuf> {
    let mut result = vec![];
    let mut dir = tokio::fs::read_dir(path).await.unwrap();
    while let Ok(Some(entry))=dir.next_entry().await {
        result.push(entry.path())
    }
    return result;
}
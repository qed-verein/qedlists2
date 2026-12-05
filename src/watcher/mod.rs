use inotify::{Inotify, StreamExt, WatchMask};
use std::path::PathBuf;
use tokio::sync::mpsc::Sender;

/// thingy that handles notify and runs the scanner on changes
/// should probably handle debouncing, could also just trigger a scan regularly?
/// to handle downtimes we should either trigger a scan on spawn or maybe even just trigger a scan every n minutes?
pub struct Watcher {
    inotify: Inotify,
    sender: Sender<()>,
}

impl Watcher {
    pub fn new(watch_dir: PathBuf, sender: Sender<()>) -> Self {
        let inotify = inotify::Inotify::init().expect("Failed to initialize inotify");
        inotify
            .watches()
            .add(watch_dir, WatchMask::MOVED_TO)
            .unwrap();
        Self { inotify, sender }
    }

    pub async fn run(self) {
        let mut buffer = [0; 4096];
        let mut stream = self
            .inotify
            .into_event_stream(&mut buffer)
            .expect("failed to init inotify");
        while let Some(_event_or_error) = stream.next().await {
            self.sender.send(()).await.unwrap();
        }
    }
}

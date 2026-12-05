use std::path::PathBuf;
use inotify::{Inotify, WatchMask};

/// thingy that handles notify and runs the scanner on changes
/// should probably handle debouncing, could also just trigger a scan regularly?
/// to handle downtimes we should either trigger a scan on spawn or maybe even just trigger a scan every n minutes?
pub struct Watcher {
    inotify: Inotify,
}

impl Watcher {
    pub fn spawn(watch_dir: PathBuf){
        let inotify = inotify::Inotify::init().expect("Failed to initialize inotify");
        inotify.watches().add(watch_dir, WatchMask::all()).unwrap();
        let watcher = Self { inotify };
        todo!("actually spawn a task here")
    }
}
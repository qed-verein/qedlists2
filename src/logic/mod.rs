use std::path::{Path, PathBuf};

/// sans-io shaped state machine that handles the logic
pub struct Forwarder {}

#[derive(Debug, PartialEq, Eq, Clone)]
pub enum Action {}

#[derive(Debug, PartialEq, Eq, Clone)]
enum ProcessingError{}

impl Forwarder {
    pub fn process(mail_path: PathBuf) -> Result<Vec<Action>, ProcessingError>{Ok(vec![])}
}
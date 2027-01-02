use super::Mailinglist;
use std::future::Future;

/// An address from the list source that we cannot send to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnsendableAddress {
    pub address: String,
    pub reason: String,
}

#[derive(Debug, Clone)]
pub struct LoadedList<L> {
    pub list: L,
    /// Left out of the list, so they can be reported.
    pub invalid_addresses: Vec<UnsendableAddress>,
}

#[derive(Debug, Clone)]
pub enum Lookup<L> {
    Found(LoadedList<L>),
    /// No list for this mailbox, it might be created later.
    Missing,
    /// The list exists, but is configured in a way we cannot handle.
    Invalid(String),
}

/// Where the lists come from.
pub trait ListSource {
    type List: Mailinglist;
    /// Errors that might go away by trying again (e.g. the database is down).
    type Error: std::error::Error;

    /// The list whose mails are delivered to the mailbox folder `mailbox`.
    fn lookup(
        &self,
        mailbox: &str,
    ) -> impl Future<Output = Result<Lookup<Self::List>, Self::Error>> + Send;
}

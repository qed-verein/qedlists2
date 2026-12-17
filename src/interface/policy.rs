use super::{MailAddress, SpamPolicy};

/// Who may send to a list and what happens to mails that are not accepted.
///
/// Authentication is not configurable: [`Access::Only`] always requires the
/// `From` address to be authenticated (DMARC pass), [`Access::Everyone`]
/// never looks at it. So a list cannot trust an address that could be forged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Policy {
    /// Who may send a new mail to the list.
    pub senders: Access,
    /// Who may reply on behalf of the list via an ident. `None`: the list
    /// does not support replies, no idents are created and mails to an ident
    /// are rejected. This is different from [`Access::nobody`], where replies
    /// are supported but each one is unaccepted.
    pub repliers: Option<Access>,
    /// Filters on the content, independent of who sent the mail.
    pub spam: SpamPolicy,
    /// What happens to mails that are not accepted (unknown or
    /// unauthenticated sender or replier, spam).
    pub unaccepted: Unaccepted,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Access {
    /// Anyone, authenticated or not.
    Everyone,
    /// Only these addresses, and only if the `From` address is authenticated.
    Only(Vec<MailAddress>),
}

impl Access {
    pub fn nobody() -> Self {
        Access::Only(vec![])
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unaccepted {
    /// Held until one of the moderators decides.
    Hold { moderators: Vec<MailAddress> },
    /// Rejected, nobody is asked. Unmoderated lists use this.
    Reject,
}

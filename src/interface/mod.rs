pub mod address;
pub mod mock;
pub mod spam;

pub use address::{InvalidAddress, MailAddress};
pub use spam::{
    AuthPolicy, AuthResult, CheckResults, FilterAction, SpamFilter, SpamPolicy, SpamResult,
    Violation,
};

/// Everything the forwarding logic needs to know about a mailinglist.
pub trait Mailinglist {
    /// The address mails to this list are sent to.
    fn address(&self) -> MailAddress;
    /// The address people know the list by, shown as `To` of forwarded mails.
    fn public_address(&self) -> MailAddress {
        self.address()
    }
    /// Whether the receivers can reply to this list (via idents).
    fn supports_replies(&self) -> bool;
    /// Whether the given address may send a mail to this list.
    fn allows_sender(&self, address: &MailAddress) -> bool;
    /// Whether the given address may reply on behalf of the list (only relevant if `supports_replies`).
    fn allows_replier(&self, address: &MailAddress) -> bool;
    /// The addresses which are notified if there is moderation to be done.
    fn moderators(&self) -> Vec<MailAddress>;
    /// The receivers if a mail comes for this list.
    fn receivers(&self) -> Vec<MailAddress>;
    /// Display name when forwarding, `name` identifies the original sender.
    fn displayname(&self, name: &str) -> String;
    /// Display name when the list itself replies (only relevant if `supports_replies`).
    fn reply_displayname(&self) -> String;
    /// Address used in the `From` header.
    fn from_address(&self) -> MailAddress;
    /// Whether the original sender is set as `Reply-To`.
    fn reply_to_original(&self) -> bool;
    /// The spam filtering (SPF, DMARC, spam result) this list wants for incoming mails.
    fn spam_filter(&self) -> SpamFilter;
}

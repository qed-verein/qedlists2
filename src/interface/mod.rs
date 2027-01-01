pub mod address;
#[cfg(test)]
pub mod mock;
pub mod policy;
pub mod recipient;
pub mod source;
pub mod spam;

pub use address::{InvalidAddress, MailAddress};
pub use policy::{Access, Policy, Unaccepted};
pub use recipient::ListRecipient;
pub use source::{ListSource, LoadedList, Lookup, UnsendableAddress};
pub use spam::{AuthResult, CheckResults, SpamPolicy, SpamResult};

/// What a `mailto:` link to the owner in the `List-*` headers (RFC 2369) asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListRequest {
    Help,
    Subscribe,
    Unsubscribe,
}

/// Everything the forwarding logic needs to know about a mailinglist.
pub trait Mailinglist {
    /// A persistent identifier for this list. The address may change over the lifetime
    /// of the list. This may never change.
    ///
    /// Ids are compared ignoring ASCII case, and are used as the label of
    /// `List-Id` (RFC 2919), so they may only consist of letters, digits and
    /// ``!#$%&'*+-/=?^_`{|}~``.
    fn id(&self) -> String;
    /// The address mails to this list are sent to.
    fn address(&self) -> MailAddress;
    /// The address people know the list by, e.g. `vorstand@qed-verein.de`
    /// instead of the internal address on the list domain.
    fn public_address(&self) -> MailAddress {
        self.address()
    }
    /// Who may send and reply, and what happens to mails that are not accepted.
    fn policy(&self) -> Policy;
    /// The receivers if a mail comes for this list.
    fn receivers(&self) -> Vec<MailAddress>;
    /// Display name when forwarding, `name` identifies the original sender.
    fn displayname(&self, name: &str) -> String;
    /// Display name when the list itself replies (only relevant if the list
    /// supports replies, see [`Policy::repliers`]).
    fn reply_displayname(&self) -> String;
    /// Address used in the `From` header.
    fn address_from(&self) -> MailAddress;
    /// Whether the original sender is set as `Reply-To`.
    fn reply_to_original(&self) -> bool;
    /// Subject of the mail to the owner that the `List-Help`,
    /// `List-Subscribe` and `List-Unsubscribe` headers link to, e.g.
    /// `Hilfe zu liste@example.org`.
    fn request_subject(&self, request: ListRequest) -> String;
}

pub mod address;
pub mod mock;

pub use address::{InvalidAddress, MailAddress};

pub trait Mailinglist: Sized {
    fn supports_replies(&self) -> bool;
    fn allows_sender(&self, address: &MailAddress) -> bool;
    fn allows_replier(&self, address: &MailAddress) -> bool;
    fn moderators(&self) -> Vec<MailAddress>;
    fn receivers(&self) -> Vec<MailAddress>;
    fn displayname(&self, address: &MailAddress) -> String;
    fn reply_displayname(&self, address: &MailAddress) -> String;
    fn header_from_address(&self) -> MailAddress;
    fn reply_to_original(&self) -> bool;
}

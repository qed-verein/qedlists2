pub mod mock;

// todo: we need to be able to
// - add, retrieve and remove the ident part
// - turn this into a lettre Mailbox
pub trait ForwardableAddress: Sized + PartialEq<Self> {
    fn get_identifier(&self) -> Option<String>;
    fn add_identifier(&self, identifier: String) -> Self;
    fn display(&self) -> String;
    fn try_from_address(address: String) -> Option<Self>;
    fn try_from_name_and_address(name: String, address: String) -> Option<Self>;
}
pub trait Mailinglist: Sized  {
    type MailAddress: ForwardableAddress+ Into<lettre::address::Address>;
    fn supports_replies(&self) -> bool;
    fn allows_sender(&self, address: &Self::MailAddress) -> bool;
    fn allows_replier(&self, address: Self::MailAddress) -> bool;
    fn moderators(&self) -> Vec<Self::MailAddress>;
    fn receivers(&self) -> Vec<Self::MailAddress>;
    fn displayname(&self, address: Self::MailAddress) -> String;
    fn reply_displayname(&self, address: Self::MailAddress) -> String;
    fn header_from_address(&self) -> Self::MailAddress;
    fn reply_to_original(&self) -> bool;
}

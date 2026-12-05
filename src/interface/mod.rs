trait Mailinglist {
    type MailAddress;
    fn supports_replies(&self) -> bool;
    fn allows_sender(&self, address: Self::MailAddress) -> bool;
    fn allows_replier(&self, address: Self::MailAddress) -> bool;
    fn receivers(&self, address: Self::MailAddress) -> Vec<Self::MailAddress>;
    fn displayname(&self, address: Self::MailAddress) -> String;
    fn reply_displayname(&self, address: Self::MailAddress) -> String;
    fn header_from_address(&self) -> Self::MailAddress;
    fn reply_to_original(&self) -> bool;

}
use crate::interface::{ForwardableAddress, Mailinglist};
use std::collections::HashSet;

#[derive(Debug, Clone)]
pub struct MockMailinglist {
    supports_replies: bool,
    allowed_senders: HashSet<String>,
    allowed_repliers: HashSet<String>,
    receivers: HashSet<String>,
    reply_to_original: bool,
}

impl Default for MockMailinglist {
    fn default() -> Self {
        Self {
            supports_replies: true,
            allowed_senders: ["foo@qed-verein.de", "bar@qed-verein.de"]
                .iter()
                .map(|s| s.to_string())
                .collect(),
            allowed_repliers: ["foo@qed-verein.de"]
                .iter()
                .map(|s| s.to_string())
                .collect(),
            receivers: ["a@qed-verein.de", "b@qed-verein.de"]
                .iter()
                .map(|s| s.to_string())
                .collect(),
            reply_to_original: true,
        }
    }
}

impl ForwardableAddress for String {
    fn get_identifier(&self) -> Option<String> {
        todo!()
    }

    fn add_identifier(&self, _identifier: String) -> Self {
        todo!()
    }

    fn display(&self) -> String {
        todo!()
    }

    fn try_from_address(_address: String) -> Option<Self> {
        todo!()
    }

    fn try_from_name_and_address(_name: String, _address: String) -> Option<Self> {
        todo!()
    }
}

impl Mailinglist for MockMailinglist {
    type MailAddress = String;

    fn supports_replies(&self) -> bool {
        self.supports_replies
    }

    fn allows_sender(&self, address: &Self::MailAddress) -> bool {
        self.allowed_senders.contains(address)
    }

    fn allows_replier(&self, address: Self::MailAddress) -> bool {
        self.allowed_repliers.contains(&address)
    }

    fn receivers(&self) -> Vec<Self::MailAddress> {
        self.receivers.iter().cloned().collect()
    }

    fn displayname(&self, address: Self::MailAddress) -> String {
        format!("{address} via Mockmailinglist")
    }

    fn reply_displayname(&self, address: Self::MailAddress) -> String {
        format!("{address} replied via Mockmailinglist")
    }

    fn header_from_address(&self) -> Self::MailAddress {
        "Mockmailinglist".to_string()
    }

    fn reply_to_original(&self) -> bool {
        self.reply_to_original
    }

    fn moderators(&self) -> Vec<Self::MailAddress> {
        todo!()
    }
}

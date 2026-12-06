use crate::interface::{MailAddress, Mailinglist};
use std::collections::HashSet;

#[derive(Debug, Clone)]
pub struct MockMailinglist {
    supports_replies: bool,
    allowed_senders: HashSet<MailAddress>,
    allowed_repliers: HashSet<MailAddress>,
    receivers: HashSet<MailAddress>,
    reply_to_original: bool,
}

fn addresses(list: &[&str]) -> HashSet<MailAddress> {
    list.iter()
        .map(|s| MailAddress::new(s).unwrap())
        .collect()
}

impl Default for MockMailinglist {
    fn default() -> Self {
        Self {
            supports_replies: true,
            allowed_senders: addresses(&["foo@qed-verein.de", "bar@qed-verein.de"]),
            allowed_repliers: addresses(&["foo@qed-verein.de"]),
            receivers: addresses(&["a@qed-verein.de", "b@qed-verein.de"]),
            reply_to_original: true,
        }
    }
}

impl Mailinglist for MockMailinglist {
    fn supports_replies(&self) -> bool {
        self.supports_replies
    }

    fn allows_sender(&self, address: &MailAddress) -> bool {
        self.allowed_senders.contains(address)
    }

    fn allows_replier(&self, address: &MailAddress) -> bool {
        self.allowed_repliers.contains(address)
    }

    fn receivers(&self) -> Vec<MailAddress> {
        self.receivers.iter().cloned().collect()
    }

    fn displayname(&self, address: &MailAddress) -> String {
        format!("{} via Mockmailinglist", address.address())
    }

    fn reply_displayname(&self, address: &MailAddress) -> String {
        format!("{} replied via Mockmailinglist", address.address())
    }

    fn header_from_address(&self) -> MailAddress {
        MailAddress::new("mock@cde-verein.de").unwrap()
    }

    fn reply_to_original(&self) -> bool {
        self.reply_to_original
    }

    fn moderators(&self) -> Vec<MailAddress> {
        todo!()
    }
}

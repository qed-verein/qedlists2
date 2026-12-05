use crate::interface::{ForwardableAddress, Mailinglist};
use std::collections::HashSet;
use std::fmt::{Display, Formatter};

#[derive(Debug, Clone)]
pub struct MockMailinglist {
    supports_replies: bool,
    allowed_senders: HashSet<Address>,
    allowed_repliers: HashSet<Address>,
    receivers: HashSet<Address>,
    reply_to_original: bool,
}

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
struct Address{user: String, domain: String}

impl From<String> for Address {
    fn from(value: String) -> Self {
        Self::from(value.as_str())
    }
}

impl From<&str> for Address {
    fn from(value: &str) -> Self {
        let mut it = value.split('@');
        let user = it.next().unwrap().to_string();
        let domain = it.next().unwrap().to_string();
        Self{user, domain}
    }
}

impl Display for Address {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.write_str(format!("{}@{}", self.user, self.domain).as_str())
    }
}

impl Default for MockMailinglist {
    fn default() -> Self {
        Self {
            supports_replies: true,
            allowed_senders: ["foo@qed-verein.de", "bar@qed-verein.de"]
                .iter()
                .map(|s| Address::from(*s))
                .collect(),
            allowed_repliers: ["foo@qed-verein.de"]
                .iter()
                .map(|s| Address::from(*s))
                .collect(),
            receivers: ["a@qed-verein.de", "b@qed-verein.de"]
                .iter()
                .map(|s| Address::from(*s))
                .collect(),
            reply_to_original: true,
        }
    }
}

impl ForwardableAddress for Address {
    fn get_identifier(&self) -> Option<String> {
        self.user.split('+').nth(1).map(|s| s.to_string())
    }

    fn add_identifier(&self, identifier: String) -> Self {
        let mut address = self.clone();
        address.user = format!("{}+{}", self.user, identifier);
        address
    }

    fn display(&self) -> String {
        format!("{}", self)
    }
}

impl Into<lettre::address::Address> for Address {
    fn into(self) -> lettre::address::Address {
        lettre::address::Address::new(self.user, self.domain).unwrap()
    }

    fn try_from_address(_address: String) -> Option<Self> {
        todo!()
    }

    fn try_from_name_and_address(_name: String, _address: String) -> Option<Self> {
        todo!()
    }
}

impl Mailinglist for MockMailinglist {
    type MailAddress = Address;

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
        "mock@cde-verein.de".into()
    }

    fn reply_to_original(&self) -> bool {
        self.reply_to_original
    }

    fn moderators(&self) -> Vec<Self::MailAddress> {
        todo!()
    }
}

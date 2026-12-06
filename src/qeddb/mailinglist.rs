use crate::interface::{MailAddress, Mailinglist};
use std::vec::Vec;

#[derive(Debug, Copy, Clone)]
pub(super) enum Kind {
    Manual,
    Function,
    Orgas,
    Participants,
    Exchange,
    Bulletin,
}

impl TryFrom<String> for Kind {
    type Error = String;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        match value.as_str() {
            "manual" => Ok(Self::Manual),
            "function" => Ok(Self::Function),
            "orgas" => Ok(Self::Orgas),
            "participants" => Ok(Self::Participants),
            "exchange" => Ok(Self::Exchange),
            "bulletin" => Ok(Self::Bulletin),
            _ => Err(value),
        }
    }
}

#[derive(Debug, Clone)]
pub(super) enum AddressFilter {
    Anyone,
    List(Vec<MailAddress>),
    Noone,
}

#[derive(Debug, Clone)]
pub(super) struct QEDMailinglist {
    pub id: i64,
    pub kind: Kind,
    pub senders: AddressFilter,
    pub receivers: Vec<MailAddress>,
    pub moderators: Vec<MailAddress>,
    pub address: MailAddress,
}

impl Mailinglist for QEDMailinglist {
    fn supports_replies(&self) -> bool {
        match self.kind {
            Kind::Manual | Kind::Participants | Kind::Exchange | Kind::Bulletin => false,
            Kind::Function | Kind::Orgas => true,
        }
    }

    fn allows_sender(&self, address: &MailAddress) -> bool {
        match &self.senders {
            AddressFilter::Anyone => true,
            AddressFilter::List(items) => items.contains(address),
            AddressFilter::Noone => false,
        }
    }

    fn allows_replier(&self, address: &MailAddress) -> bool {
        self.receivers.contains(address)
    }

    fn receivers(&self) -> Vec<MailAddress> {
        self.receivers.clone()
    }

    fn displayname(&self, address: &MailAddress) -> String {
        format!("{} via {}", address, self.address.display_name().unwrap_or_default())
    }

    fn reply_displayname(&self, address: &MailAddress) -> String {
        _ = address;
        self.address.display_name().unwrap_or_default().to_string()
    }

    fn header_from_address(&self) -> MailAddress {
        self.address.clone()
    }

    fn reply_to_original(&self) -> bool {
        match self.kind {
            Kind::Manual | Kind::Participants | Kind::Exchange | Kind::Bulletin => false,
            Kind::Function | Kind::Orgas => true,
        }
    }

    fn moderators(&self) -> Vec<MailAddress> {
        return self.moderators.clone();
    }
}

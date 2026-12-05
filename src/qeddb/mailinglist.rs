use crate::interface::{ForwardableAddress, Mailinglist};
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
    List(Vec<QEDMailAddress>),
    Noone,
}

#[derive(Debug, Clone)]
pub(super) struct QEDMailinglist {
    pub id: i64,
    pub kind: Kind,
    pub senders: AddressFilter,
    pub receivers: Vec<QEDMailAddress>,
    pub moderators: Vec<QEDMailAddress>,
    pub address: QEDMailAddress,
}

#[derive(Debug, Clone)]
pub(super) struct QEDMailAddress {
    name: String,
    local_part: String,
    domain: String,
}

impl QEDMailAddress {
    pub(super) fn init_no_name(address: String) -> Option<Self> {
        let parts = address.split_once("@")?;
        Some(Self {
            name: String::new(),
            local_part: parts.0.into(),
            domain: parts.1.into(),
        })
    }

    pub fn init(name: String, address: String) -> Option<Self> {
        let parts = address.split_once("@")?;
        Some(Self {
            name: name,
            local_part: parts.0.into(),
            domain: parts.1.into(),
        })
    }
}

impl ForwardableAddress for QEDMailAddress {
    fn get_identifier(&self) -> Option<String> {
        self.local_part.split_once("+").map(|it| it.1.into())
    }

    fn add_identifier(&self, identifier: String) -> Self {
        // TODO: What if we already have a +?
        let mut result = self.clone();
        result.local_part += &identifier;
        result
    }

    fn display(&self) -> String {
        format!("{} <{}@{}>", self.name, self.local_part, self.domain)
    }

    fn try_from_address(address: String) -> Option<Self> {
        QEDMailAddress::init_no_name(address)
    }

    fn try_from_name_and_address(name: String, address: String) -> Option<Self> {
        QEDMailAddress::init(name, address)
    }
}

impl PartialEq for QEDMailAddress {
    fn eq(&self, other: &Self) -> bool {
        self.local_part.eq_ignore_ascii_case(&other.local_part)
            && self.domain.eq_ignore_ascii_case(&other.domain)
    }
}

impl Mailinglist for QEDMailinglist {
    type MailAddress = QEDMailAddress;

    fn supports_replies(&self) -> bool {
        match self.kind {
            Kind::Manual | Kind::Participants | Kind::Exchange | Kind::Bulletin => false,
            Kind::Function | Kind::Orgas => true,
        }
    }

    fn allows_sender(&self, address: &Self::MailAddress) -> bool {
        match &self.senders {
            AddressFilter::Anyone => true,
            AddressFilter::List(items) => items.contains(&address),
            AddressFilter::Noone => false,
        }
    }

    fn allows_replier(&self, address: Self::MailAddress) -> bool {
        self.receivers.contains(&address)
    }

    fn receivers(&self) -> Vec<Self::MailAddress> {
        self.receivers.clone()
    }

    fn displayname(&self, address: Self::MailAddress) -> String {
        format!("{} via {}", address.display(), self.address.name)
    }

    fn reply_displayname(&self, address: Self::MailAddress) -> String {
        _ = address;
        self.address.name.clone()
    }

    fn header_from_address(&self) -> Self::MailAddress {
        self.address.clone()
    }

    fn reply_to_original(&self) -> bool {
        match self.kind {
            Kind::Manual | Kind::Participants | Kind::Exchange | Kind::Bulletin => false,
            Kind::Function | Kind::Orgas => true,
        }
    }

    fn moderators(&self) -> Vec<Self::MailAddress> {
        return self.moderators.clone();
    }
}

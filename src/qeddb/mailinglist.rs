use super::error::Error;
use crate::interface::{
    AuthPolicy, FilterAction, MailAddress, Mailinglist, SpamFilter, SpamPolicy,
};
use std::vec::Vec;

const NO_REPLY_ADDRESS: &str = "no-reply@qed-verein.de";
const LIST_DOMAIN: &str = "lists.qed-verein.de";
const DOMAIN: &str = "qed-verein.de";

#[derive(Debug, Copy, Clone, sqlx::Type)]
#[sqlx(type_name = "kind", rename_all = "snake_case")]
pub enum Kind {
    Manual,
    Function,
    Organizers,
    Participants,
    Exchange,
    Bulletin,
}
#[derive(Debug, Copy, Clone, sqlx::Type)]
#[sqlx(type_name = "moderation_state", rename_all = "snake_case")]
pub enum ModerationState {
    Never,
    Always,
    UnknownSenders,
}

#[derive(Debug, Clone)]
pub struct QEDMailinglist {
    pub id: i64,
    pub kind: Kind,
    pub senders: Vec<MailAddress>,
    pub receivers: Vec<MailAddress>,
    pub moderators: Vec<MailAddress>,
    pub moderation_state: ModerationState,
    /// The address mails to the list are sent to.
    pub address: MailAddress,
    /// The address used in the `From` header.
    pub from_address: MailAddress,
    pub display_name: String,
}

/// Given a title returns pair of (own address, address to use as from)
/// Mostly twice <title>@lists.qed-verein.de
/// For function: <title>@lists.qed-verein, title@qed-verein.de
/// For participants: <veranstaltung>-teilis@lists, <veranstaltung>-orgas@lists
pub fn list_addresses(kind: Kind, title: &str) -> Result<(MailAddress, MailAddress), Error> {
    let invalid = |address: &str| Error::InvalidAddress {
        address: address.to_string(),
        name: title.to_string(),
    };
    let on_list_domain = |local_part: &str| {
        let address = format!("{local_part}@{LIST_DOMAIN}");
        MailAddress::new(&address).map_err(|_| invalid(&address))
    };

    let address = on_list_domain(title)?;
    let from_address = match kind {
        Kind::Manual | Kind::Bulletin => {
            MailAddress::new(NO_REPLY_ADDRESS).expect("constant address is valid")
        }
        Kind::Participants => {
            let base = title
                .strip_suffix("-teilis")
                .ok_or_else(|| Error::InvalidTitle {
                    title: title.to_string(),
                })?;
            on_list_domain(&format!("{base}-orgas"))?
        }
        Kind::Organizers | Kind::Exchange => address.clone(),
        Kind::Function => {
            let address = format!("{title}@{DOMAIN}");
            MailAddress::new(&address).map_err(|_| invalid(&address))?
        }
    };
    Ok((address, from_address))
}

impl QEDMailinglist {
    fn is_legacy(&self) -> bool {
        matches!(self.kind, Kind::Manual | Kind::Bulletin)
    }
}

impl Mailinglist for QEDMailinglist {
    fn address(&self) -> MailAddress {
        self.address.clone()
    }

    fn supports_replies(&self) -> bool {
        matches!(self.kind, Kind::Function | Kind::Organizers)
    }

    fn allows_sender(&self, address: &MailAddress) -> bool {
        return match self.moderation_state {
            ModerationState::Never => true,
            ModerationState::Always => false,
            ModerationState::UnknownSenders => self.senders.contains(address),
        };
    }

    fn allows_replier(&self, address: &MailAddress) -> bool {
        self.receivers.contains(address)
    }

    fn receivers(&self) -> Vec<MailAddress> {
        self.receivers.clone()
    }

    fn moderators(&self) -> Vec<MailAddress> {
        self.moderators.clone()
    }

    fn displayname(&self, name: &str) -> String {
        match self.kind {
            Kind::Function | Kind::Organizers | Kind::Exchange => {
                format!("{name} via {}", self.display_name)
            }
            Kind::Participants => self.display_name.clone(),
            Kind::Manual | Kind::Bulletin => name.to_string(),
        }
    }

    fn reply_displayname(&self) -> String {
        self.display_name.clone()
    }

    fn from_address(&self) -> MailAddress {
        self.from_address.clone()
    }

    fn reply_to_original(&self) -> bool {
        self.is_legacy()
    }

    fn spam_filter(&self) -> SpamFilter {
        match self.kind {
            Kind::Function => SpamFilter {
                spf: AuthPolicy::RejectFail,
                dmarc: AuthPolicy::RejectFail,
                spam: SpamPolicy::Ignore,
                action: FilterAction::Reject,
            },
            Kind::Manual
            | Kind::Organizers
            | Kind::Participants
            | Kind::Exchange
            | Kind::Bulletin => SpamFilter {
                spf: AuthPolicy::RequirePass,
                dmarc: AuthPolicy::RequirePass,
                spam: SpamPolicy::RejectSpam,
                action: FilterAction::Hold,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn addresses(kind: Kind, title: &str) -> Result<(String, String), Error> {
        list_addresses(kind, title).map(|(a, f)| (a.address(), f.address()))
    }

    #[test]
    fn teilis_send_from_the_orgas_list() {
        assert_eq!(
            addresses(Kind::Participants, "wuerzburg27-teilis").unwrap(),
            (
                "wuerzburg27-teilis@lists.qed-verein.de".into(),
                "wuerzburg27-orgas@lists.qed-verein.de".into()
            )
        );
        assert!(matches!(
            addresses(Kind::Participants, "wuerzburg27"),
            Err(Error::InvalidTitle { .. })
        ));
    }

    #[test]
    fn other_lists() {
        assert_eq!(
            addresses(Kind::Function, "vorstand").unwrap(),
            (
                "vorstand@lists.qed-verein.de".into(),
                "vorstand@qed-verein.de".into()
            )
        );
        assert_eq!(
            addresses(Kind::Organizers, "wuerzburg27-orgas").unwrap(),
            (
                "wuerzburg27-orgas@lists.qed-verein.de".into(),
                "wuerzburg27-orgas@lists.qed-verein.de".into(),
            )
        );
        assert_eq!(
            addresses(Kind::Bulletin, "newsletter").unwrap(),
            (
                "newsletter@lists.qed-verein.de".into(),
                "no-reply@qed-verein.de".into()
            )
        );
    }
}

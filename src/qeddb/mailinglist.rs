use super::error::Error;
use crate::interface::{
    Access, ListRequest, MailAddress, Mailinglist, Policy, SpamPolicy, Unaccepted,
};
use std::vec::Vec;

pub const DEFAULT_DOMAIN: &str = "qed-verein.de";

/// The domains and addresses the addresses of the lists are built from.
#[derive(Debug, Clone)]
pub struct Domains {
    /// Domain for the function addresses, e.g. `qed-verein.de`.
    pub domain: String,
    /// Domain the lists receive their mails on, e.g. `lists.qed-verein.de`.
    pub list_domain: String,
    pub no_reply_address: String,
}

impl Domains {
    /// Derives `list_domain` and `no_reply_address` from `domain`, unless given.
    pub fn new(domain: &str, list_domain: Option<&str>, no_reply_address: Option<&str>) -> Domains {
        Domains {
            domain: domain.to_string(),
            list_domain: list_domain
                .map(str::to_string)
                .unwrap_or_else(|| format!("lists.{domain}")),
            no_reply_address: no_reply_address
                .map(str::to_string)
                .unwrap_or_else(|| format!("no-reply@{domain}")),
        }
    }
}

impl Default for Domains {
    fn default() -> Domains {
        Domains::new(DEFAULT_DOMAIN, None, None)
    }
}

#[derive(Debug, Copy, Clone, sqlx::Type)]
#[sqlx(type_name = "kind", rename_all = "snake_case")]
pub enum Kind {
    Manual,
    Function,
    Organizers,
    Participants,
    Exchange,
    Bulletin,
    ParticipantsLegacy,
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

/// The address of the list called `title` (`<title>@<list domain>`) and the
/// address it sends from. That is the list itself, except for function lists
/// (`<title>@<domain>`), `-teilis` lists (their orgas list
/// `<event>-orgas@<list domain>`) and lists nobody should reply to
/// (`no_reply_address`).
pub fn list_addresses(
    kind: Kind,
    title: &str,
    domains: &Domains,
) -> Result<(MailAddress, MailAddress), Error> {
    let invalid = |address: &str| Error::InvalidAddress {
        address: address.to_string(),
        name: title.to_string(),
    };
    let on_list_domain = |local_part: &str| {
        let address = format!("{local_part}@{}", domains.list_domain);
        MailAddress::new(&address).map_err(|_| invalid(&address))
    };

    let address = on_list_domain(title)?;
    let from_address = match kind {
        Kind::Manual | Kind::Bulletin | Kind::ParticipantsLegacy => {
            MailAddress::new(&domains.no_reply_address)
                .map_err(|_| invalid(&domains.no_reply_address))?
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
            let address = format!("{title}@{}", domains.domain);
            MailAddress::new(&address).map_err(|_| invalid(&address))?
        }
    };
    Ok((address, from_address))
}

impl QEDMailinglist {
    fn is_legacy(&self) -> bool {
        matches!(
            self.kind,
            Kind::Manual | Kind::Bulletin | Kind::ParticipantsLegacy
        )
    }
}

impl Mailinglist for QEDMailinglist {
    fn id(&self) -> String {
        format!("{}", self.id)
    }

    fn address(&self) -> MailAddress {
        self.address.clone()
    }

    fn public_address(&self) -> MailAddress {
        match self.kind {
            Kind::Function => self.from_address.clone(),
            _ => self.address.clone(),
        }
    }

    fn policy(&self) -> Policy {
        let hold = || Unaccepted::Hold {
            moderators: self.moderators.clone(),
        };
        let (senders, spam, unaccepted) = match self.moderation_state {
            ModerationState::Never => (Access::Everyone, SpamPolicy::Ignore, hold()),
            ModerationState::UnknownSenders => (
                Access::Only(self.senders.clone()),
                SpamPolicy::FilterSpam,
                hold(),
            ),
            ModerationState::Always => (Access::nobody(), SpamPolicy::FilterSpam, hold()),
        };
        let repliers = match self.kind {
            Kind::Function | Kind::Organizers => Some(Access::Only(self.receivers.clone())),
            Kind::Manual
            | Kind::Participants
            | Kind::Exchange
            | Kind::Bulletin
            | Kind::ParticipantsLegacy => None,
        };
        Policy {
            senders,
            repliers,
            spam,
            unaccepted,
        }
    }

    fn receivers(&self) -> Vec<MailAddress> {
        self.receivers.clone()
    }

    fn displayname(&self, name: &str) -> String {
        match self.kind {
            Kind::Function | Kind::Organizers | Kind::Exchange => {
                format!("{name} via {}", self.display_name)
            }
            Kind::Participants => self.display_name.clone(),
            Kind::Manual | Kind::Bulletin | Kind::ParticipantsLegacy => name.to_string(),
        }
    }

    fn reply_displayname(&self) -> String {
        self.display_name.clone()
    }

    fn address_from(&self) -> MailAddress {
        self.from_address.clone()
    }

    fn reply_to_original(&self) -> bool {
        self.is_legacy()
    }

    fn request_subject(&self, request: ListRequest) -> String {
        let action = match request {
            ListRequest::Help => "Hilfe zu",
            ListRequest::Subscribe => "Eintragen in",
            ListRequest::Unsubscribe => "Austragen aus",
        };
        format!("{action} {}", self.public_address().address())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn addresses(kind: Kind, title: &str) -> Result<(String, String), Error> {
        list_addresses(kind, title, &Domains::default()).map(|(a, f)| (a.address(), f.address()))
    }

    #[test]
    fn domains_are_configurable() {
        let domains = Domains::new("example.org", None, None);
        let (address, from) = list_addresses(Kind::Function, "vorstand", &domains).unwrap();
        assert_eq!(address.address(), "vorstand@lists.example.org");
        assert_eq!(from.address(), "vorstand@example.org");
        let (_, from) = list_addresses(Kind::Bulletin, "news", &domains).unwrap();
        assert_eq!(from.address(), "no-reply@example.org");

        let domains = Domains::new(
            "example.org",
            Some("l.example.net"),
            Some("nobody@example.net"),
        );
        let (address, from) = list_addresses(Kind::Manual, "news", &domains).unwrap();
        assert_eq!(address.address(), "news@l.example.net");
        assert_eq!(from.address(), "nobody@example.net");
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

    fn list(kind: Kind, title: &str) -> QEDMailinglist {
        let (address, from_address) = list_addresses(kind, title, &Domains::default()).unwrap();
        QEDMailinglist {
            id: 1,
            kind,
            senders: vec![],
            receivers: vec![],
            moderators: vec![],
            moderation_state: ModerationState::Never,
            address,
            from_address,
            display_name: title.to_string(),
        }
    }

    #[test]
    fn policy_follows_the_moderation_state() {
        let address = |a: &str| MailAddress::new(a).unwrap();
        let mut list = list(Kind::Organizers, "wuerzburg27-orgas");
        list.senders = vec![address("s@example.org")];
        list.receivers = vec![address("r@example.org")];
        list.moderators = vec![address("m@example.org")];
        let hold = Unaccepted::Hold {
            moderators: list.moderators.clone(),
        };

        let policy = list.policy();
        assert_eq!(policy.senders, Access::Everyone);
        assert_eq!(policy.repliers, Some(Access::Only(list.receivers.clone())));
        assert_eq!(policy.unaccepted, hold);
        assert_eq!(policy.spam, SpamPolicy::Ignore);

        list.moderation_state = ModerationState::UnknownSenders;
        let policy = list.policy();
        assert_eq!(policy.senders, Access::Only(list.senders.clone()));
        assert_eq!(policy.unaccepted, hold);
        assert_eq!(policy.spam, SpamPolicy::FilterSpam);

        list.moderation_state = ModerationState::Always;
        let policy = list.policy();
        assert_eq!(policy.senders, Access::nobody());
        assert_eq!(policy.unaccepted, hold);
        assert_eq!(policy.spam, SpamPolicy::FilterSpam);
    }

    #[test]
    fn only_function_and_organizer_lists_support_replies() {
        let supports = |kind, title| list(kind, title).policy().repliers.is_some();
        assert!(supports(Kind::Function, "vorstand"));
        assert!(supports(Kind::Organizers, "wuerzburg27-orgas"));
        assert!(!supports(Kind::Participants, "wuerzburg27-teilis"));
        assert!(!supports(Kind::Exchange, "wuerzburg27"));
        assert!(!supports(Kind::Manual, "news"));
        assert!(!supports(Kind::Bulletin, "newsletter"));
    }

    #[test]
    fn public_address_of_function_lists_is_on_the_main_domain() {
        let public = |kind, title| list(kind, title).public_address().address();
        assert_eq!(public(Kind::Function, "vorstand"), "vorstand@qed-verein.de");
        assert_eq!(
            public(Kind::Participants, "wuerzburg27-teilis"),
            "wuerzburg27-teilis@lists.qed-verein.de"
        );
        assert_eq!(
            public(Kind::Bulletin, "newsletter"),
            "newsletter@lists.qed-verein.de"
        );
    }

    #[test]
    fn request_subjects_name_the_public_address() {
        let vorstand = list(Kind::Function, "vorstand");
        assert_eq!(
            vorstand.request_subject(ListRequest::Unsubscribe),
            "Austragen aus vorstand@qed-verein.de"
        );
        let orgas = list(Kind::Organizers, "wuerzburg27-orgas");
        assert_eq!(
            orgas.request_subject(ListRequest::Help),
            "Hilfe zu wuerzburg27-orgas@lists.qed-verein.de"
        );
    }

    #[test]
    fn old_participant_lists_are_legacy() {
        assert_eq!(
            addresses(Kind::ParticipantsLegacy, "wuerzburg26-teilnehmer").unwrap(),
            (
                "wuerzburg26-teilnehmer@lists.qed-verein.de".into(),
                "no-reply@qed-verein.de".into()
            )
        );
        let list = list(Kind::ParticipantsLegacy, "wuerzburg26-teilnehmer");
        assert!(list.reply_to_original());
        assert_eq!(list.policy().repliers, None);
        assert_eq!(list.displayname("Max"), "Max");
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

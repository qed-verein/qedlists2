use crate::interface::{
    Access, ListRequest, MailAddress, Mailinglist, Policy, SpamPolicy, Unaccepted,
};

#[derive(Debug, Clone)]
pub struct MockMailinglist {
    pub address: MailAddress,
    pub policy: Policy,
    pub receivers: Vec<MailAddress>,
    /// `Some`: the display name is `$name via <suffix>`. `None`: it is
    /// `fixed_display_name`, or just `$name` if that is empty.
    pub display_suffix: Option<String>,
    pub fixed_display_name: String,
    pub reply_display_name: String,
    pub from_address: MailAddress,
    pub reply_to_original: bool,
}

fn addr(address: &str) -> MailAddress {
    MailAddress::new(address).unwrap()
}

fn addrs(list: &[&str]) -> Vec<MailAddress> {
    list.iter().map(|a| addr(a)).collect()
}

fn hold() -> Unaccepted {
    Unaccepted::Hold {
        moderators: addrs(&["webmaster@qed-verein.de"]),
    }
}

/// Only `senders` may write, no replies, unaccepted mails are held for the
/// webmaster.
fn moderated(senders: Vec<MailAddress>) -> Policy {
    Policy {
        senders: Access::Only(senders),
        repliers: None,
        spam: SpamPolicy::Ignore,
        unaccepted: hold(),
    }
}

impl MockMailinglist {
    /// Vorstand: unmoderated, everyone may write, only the receivers reply.
    pub fn vorstand() -> Self {
        let receivers = addrs(&["v1@qed-verein.de", "v2@qed-verein.de"]);
        Self {
            address: addr("vorstand@qed-verein.de"),
            policy: Policy {
                senders: Access::Everyone,
                repliers: Some(Access::Only(receivers.clone())),
                spam: SpamPolicy::Ignore,
                unaccepted: Unaccepted::Reject,
            },
            receivers,
            display_suffix: Some("QED-Vorstand".into()),
            fixed_display_name: String::new(),
            reply_display_name: "QED-Vorstand".into(),
            from_address: addr("vorstand@qed-verein.de"),
            reply_to_original: false,
        }
    }

    /// `*-teilis`: only orgas may write, everyone is shown the list as sender.
    pub fn teilis() -> Self {
        Self {
            address: addr("wuerzburg27-teilis@lists.qed-verein.de"),
            policy: moderated(addrs(&["orga@qed-verein.de"])),
            receivers: addrs(&["t1@qed-verein.de", "t2@qed-verein.de"]),
            display_suffix: None,
            fixed_display_name: "Orgas Würzburg27".into(),
            reply_display_name: String::new(),
            from_address: addr("wuerzburg27@lists.qed-verein.de"),
            reply_to_original: false,
        }
    }

    /// `*-austausch`: teilis talk to each other.
    pub fn austausch() -> Self {
        let teilis = addrs(&["t1@qed-verein.de", "t2@qed-verein.de"]);
        Self {
            address: addr("wuerzburg27-austausch@lists.qed-verein.de"),
            policy: moderated(teilis.clone()),
            receivers: teilis,
            display_suffix: Some("Würzburg27".into()),
            fixed_display_name: String::new(),
            reply_display_name: String::new(),
            from_address: addr("wuerzburg27-austausch@lists.qed-verein.de"),
            reply_to_original: false,
        }
    }

    /// Bestandsadresse like the newsletter.
    pub fn legacy() -> Self {
        Self {
            address: addr("newsletter@lists.qed-verein.de"),
            policy: moderated(addrs(&["vorstand@qed-verein.de"])),
            receivers: addrs(&["m1@qed-verein.de", "m2@qed-verein.de"]),
            display_suffix: None,
            fixed_display_name: String::new(),
            reply_display_name: String::new(),
            from_address: addr("no-reply@qed-verein.de"),
            reply_to_original: true,
        }
    }
}

impl Default for MockMailinglist {
    fn default() -> Self {
        Self::vorstand()
    }
}

impl Mailinglist for MockMailinglist {
    fn id(&self) -> String {
        format!("id-{}", self.address.local_part())
    }
    fn address(&self) -> MailAddress {
        self.address.clone()
    }

    fn policy(&self) -> Policy {
        self.policy.clone()
    }

    fn receivers(&self) -> Vec<MailAddress> {
        self.receivers.clone()
    }

    fn displayname(&self, name: &str) -> String {
        match &self.display_suffix {
            Some(suffix) => format!("{name} via {suffix}"),
            None if self.fixed_display_name.is_empty() => name.to_string(),
            None => self.fixed_display_name.clone(),
        }
    }

    fn reply_displayname(&self) -> String {
        self.reply_display_name.clone()
    }

    fn address_from(&self) -> MailAddress {
        self.from_address.clone()
    }

    fn reply_to_original(&self) -> bool {
        self.reply_to_original
    }

    fn request_subject(&self, request: ListRequest) -> String {
        format!("{request:?} {}", self.public_address().address())
    }
}

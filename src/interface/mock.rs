use crate::interface::{MailAddress, Mailinglist, SpamFilter};
use std::collections::HashSet;

#[derive(Debug, Clone)]
pub struct MockMailinglist {
    pub address: MailAddress,
    pub supports_replies: bool,
    /// `None` allows everyone.
    pub allowed_senders: Option<HashSet<MailAddress>>,
    pub allowed_repliers: HashSet<MailAddress>,
    pub receivers: Vec<MailAddress>,
    pub moderators: Vec<MailAddress>,
    /// `Some`: the display name is `$name via <suffix>`. `None`: it is
    /// `fixed_display_name`, or just `$name` if that is empty.
    pub display_suffix: Option<String>,
    pub fixed_display_name: String,
    pub reply_display_name: String,
    pub from_address: MailAddress,
    pub reply_to_original: bool,
    pub spam_filter: SpamFilter,
}

fn addr(address: &str) -> MailAddress {
    MailAddress::new(address).unwrap()
}

fn addrs(list: &[&str]) -> Vec<MailAddress> {
    list.iter().map(|a| addr(a)).collect()
}

impl MockMailinglist {
    /// Vorstand: everyone may write, only the receivers reply.
    pub fn vorstand() -> Self {
        let receivers = addrs(&["v1@qed-verein.de", "v2@qed-verein.de"]);
        Self {
            address: addr("vorstand@qed-verein.de"),
            supports_replies: true,
            allowed_senders: None,
            allowed_repliers: receivers.iter().cloned().collect(),
            receivers,
            moderators: addrs(&["webmaster@qed-verein.de"]),
            display_suffix: Some("QED-Vorstand".into()),
            fixed_display_name: String::new(),
            reply_display_name: "QED-Vorstand".into(),
            from_address: addr("vorstand@qed-verein.de"),
            reply_to_original: false,
            spam_filter: SpamFilter::DISABLED,
        }
    }

    /// `*-teilis`: only orgas may write, everyone is shown the list as sender.
    pub fn teilis() -> Self {
        Self {
            address: addr("wuerzburg27-teilis@lists.qed-verein.de"),
            supports_replies: false,
            allowed_senders: Some(addrs(&["orga@qed-verein.de"]).into_iter().collect()),
            allowed_repliers: HashSet::new(),
            receivers: addrs(&["t1@qed-verein.de", "t2@qed-verein.de"]),
            moderators: addrs(&["webmaster@qed-verein.de"]),
            display_suffix: None,
            fixed_display_name: "Orgas Würzburg27".into(),
            reply_display_name: String::new(),
            from_address: addr("wuerzburg27@lists.qed-verein.de"),
            reply_to_original: false,
            spam_filter: SpamFilter::DISABLED,
        }
    }

    /// `*-austausch`: teilis talk to each other.
    pub fn austausch() -> Self {
        let teilis = addrs(&["t1@qed-verein.de", "t2@qed-verein.de"]);
        Self {
            address: addr("wuerzburg27-austausch@lists.qed-verein.de"),
            supports_replies: false,
            allowed_senders: Some(teilis.iter().cloned().collect()),
            allowed_repliers: HashSet::new(),
            receivers: teilis,
            moderators: addrs(&["webmaster@qed-verein.de"]),
            display_suffix: Some("Würzburg27".into()),
            fixed_display_name: String::new(),
            reply_display_name: String::new(),
            from_address: addr("wuerzburg27-austausch@lists.qed-verein.de"),
            reply_to_original: false,
            spam_filter: SpamFilter::DISABLED,
        }
    }

    /// Bestandsadresse like the newsletter.
    pub fn legacy() -> Self {
        Self {
            address: addr("newsletter@lists.qed-verein.de"),
            supports_replies: false,
            allowed_senders: Some(addrs(&["vorstand@qed-verein.de"]).into_iter().collect()),
            allowed_repliers: HashSet::new(),
            receivers: addrs(&["m1@qed-verein.de", "m2@qed-verein.de"]),
            moderators: addrs(&["webmaster@qed-verein.de"]),
            display_suffix: None,
            fixed_display_name: String::new(),
            reply_display_name: String::new(),
            from_address: addr("no-reply@qed-verein.de"),
            reply_to_original: true,
            spam_filter: SpamFilter::DISABLED,
        }
    }
}

impl Default for MockMailinglist {
    fn default() -> Self {
        Self::vorstand()
    }
}

impl Mailinglist for MockMailinglist {
    fn address(&self) -> MailAddress {
        self.address.clone()
    }

    fn supports_replies(&self) -> bool {
        self.supports_replies
    }

    fn allows_sender(&self, address: &MailAddress) -> bool {
        self.allowed_senders
            .as_ref()
            .is_none_or(|senders| senders.contains(address))
    }

    fn allows_replier(&self, address: &MailAddress) -> bool {
        self.allowed_repliers.contains(address)
    }

    fn receivers(&self) -> Vec<MailAddress> {
        self.receivers.clone()
    }

    fn moderators(&self) -> Vec<MailAddress> {
        self.moderators.clone()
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

    fn from_address(&self) -> MailAddress {
        self.from_address.clone()
    }

    fn reply_to_original(&self) -> bool {
        self.reply_to_original
    }

    fn spam_filter(&self) -> SpamFilter {
        self.spam_filter
    }
}

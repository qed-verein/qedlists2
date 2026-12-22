use super::MailAddress;

#[derive(Debug, Copy, Clone, PartialEq, Eq, Default)]
pub enum AuthResult {
    Pass,
    Fail,
    SoftFail,
    Neutral,
    #[default]
    None,
    TempError,
    PermError,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum SpamResult {
    #[default]
    Ham,
    Suspicious,
    Spam,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CheckResults {
    pub spf: AuthResult,
    pub dmarc: AuthResult,
    /// The `From` domain the DMARC result is for (`header.from`).
    pub dmarc_domain: Option<String>,
    pub spam: SpamResult,
}

impl CheckResults {
    /// The DMARC result for `from`. A result for another domain does not
    /// count ([`AuthResult::None`]): then the checker read a different
    /// `From` than we did, so its result says nothing about ours.
    pub fn dmarc_for(&self, from: &MailAddress) -> AuthResult {
        match &self.dmarc_domain {
            Some(domain) if domain.eq_ignore_ascii_case(from.domain()) => self.dmarc,
            _ => AuthResult::None,
        }
    }
}

/// Which mails count as spam. Spam is not accepted: what happens to it is
/// decided by [`Policy::unaccepted`](super::Policy::unaccepted), so it is held
/// for moderation or rejected.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Default)]
pub enum SpamPolicy {
    #[default]
    Ignore,
    /// Mails classified as spam are not accepted.
    FilterSpam,
    /// Mails classified as spam or suspicious are not accepted.
    FilterSuspicious,
}

impl SpamPolicy {
    pub fn is_violated_by(self, result: SpamResult) -> bool {
        match self {
            SpamPolicy::Ignore => false,
            SpamPolicy::FilterSpam => !matches!(result, SpamResult::Suspicious | SpamResult::Ham),
            SpamPolicy::FilterSuspicious => result != SpamResult::Ham,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spam_levels() {
        use SpamResult::*;
        let ignore = SpamPolicy::Ignore;
        let filter_spam = SpamPolicy::FilterSpam;
        let filter_suspicious = SpamPolicy::FilterSuspicious;
        assert!(!ignore.is_violated_by(Spam));
        assert!(!filter_spam.is_violated_by(Ham));
        assert!(!filter_spam.is_violated_by(Suspicious));
        assert!(filter_spam.is_violated_by(Spam));
        assert!(!filter_suspicious.is_violated_by(Ham));
        assert!(filter_suspicious.is_violated_by(Suspicious));
        assert!(filter_suspicious.is_violated_by(Spam));
    }

    #[test]
    fn dmarc_only_counts_for_its_domain() {
        let checks = CheckResults {
            dmarc: AuthResult::Pass,
            dmarc_domain: Some("Example.org".into()),
            ..Default::default()
        };
        let from = |a: &str| MailAddress::new(a).unwrap();
        assert_eq!(checks.dmarc_for(&from("a@example.ORG")), AuthResult::Pass);
        assert_eq!(checks.dmarc_for(&from("a@qed-verein.de")), AuthResult::None);
        let without_domain = CheckResults {
            dmarc_domain: None,
            ..checks
        };
        assert_eq!(
            without_domain.dmarc_for(&from("a@example.org")),
            AuthResult::None
        );
    }
}

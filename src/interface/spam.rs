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

#[derive(Debug, Copy, Clone, PartialEq, Eq, Default)]
pub struct CheckResults {
    pub spf: AuthResult,
    pub dmarc: AuthResult,
    pub spam: SpamResult,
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
}

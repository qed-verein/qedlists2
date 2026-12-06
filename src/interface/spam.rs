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

#[derive(Debug, Copy, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Violation {
    #[error("SPF check not passed ({0:?})")]
    Spf(AuthResult),
    #[error("DMARC check not passed ({0:?})")]
    Dmarc(AuthResult),
    #[error("Classified as {0:?} by the spam filter")]
    Spam(SpamResult),
}

#[derive(Debug, Copy, Clone, PartialEq, Eq, Default)]
pub enum AuthPolicy {
    Ignore,
    /// Only explicit fails are filtered, inconclusive (none/neutral/errors) passes.
    RejectFail,
    /// Only explicit passes are allowed.
    #[default]
    RequirePass,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq, Default)]
pub enum SpamPolicy {
    #[default]
    Ignore,
    /// Mails are filtered if they are classified as spam.
    RejectSpam,
    /// Mails are filtered if they are classified as spam or are suspicious.
    RejectSuspicious,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq, Default)]
pub enum FilterAction {
    #[default]
    Hold,
    Reject,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq, Default)]
pub struct SpamFilter {
    pub spf: AuthPolicy,
    pub dmarc: AuthPolicy,
    pub spam: SpamPolicy,
    pub action: FilterAction,
}

impl AuthPolicy {
    fn is_violated_by(self, result: AuthResult) -> bool {
        match self {
            AuthPolicy::Ignore => false,
            AuthPolicy::RejectFail => matches!(result, AuthResult::Fail | AuthResult::SoftFail),
            AuthPolicy::RequirePass => result != AuthResult::Pass,
        }
    }
}

impl SpamPolicy {
    fn is_violated_by(self, result: SpamResult) -> bool {
        match self {
            SpamPolicy::Ignore => false,
            SpamPolicy::RejectSpam => !matches!(result, SpamResult::Suspicious | SpamResult::Ham),
            SpamPolicy::RejectSuspicious => result != SpamResult::Ham,
        }
    }
}

impl SpamFilter {
    /// A filter that checks nothing.
    pub const DISABLED: Self = Self {
        spf: AuthPolicy::Ignore,
        dmarc: AuthPolicy::Ignore,
        spam: SpamPolicy::Ignore,
        action: FilterAction::Hold,
    };

    pub fn evaluate(&self, results: &CheckResults) -> Option<Violation> {
        if self.spf.is_violated_by(results.spf) {
            Some(Violation::Spf(results.spf))
        } else if self.dmarc.is_violated_by(results.dmarc) {
            Some(Violation::Dmarc(results.dmarc))
        } else if self.spam.is_violated_by(results.spam) {
            Some(Violation::Spam(results.spam))
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn results(spf: AuthResult, dmarc: AuthResult, spam: SpamResult) -> CheckResults {
        CheckResults { spf, dmarc, spam }
    }

    #[test]
    fn default_is_strict() {
        let filter = SpamFilter::default();
        assert_eq!(filter.spf, AuthPolicy::RequirePass);
        assert_eq!(filter.dmarc, AuthPolicy::RequirePass);
        assert_eq!(filter.action, FilterAction::Hold);
        assert_eq!(
            filter.evaluate(&CheckResults::default()),
            Some(Violation::Spf(AuthResult::None))
        );
    }

    #[test]
    fn disabled_filter_accepts_everything() {
        let bad = results(AuthResult::Fail, AuthResult::Fail, SpamResult::Spam);
        assert_eq!(SpamFilter::DISABLED.evaluate(&bad), None);
    }

    #[test]
    fn reject_fail_only_filters_explicit_failures() {
        let filter = SpamFilter {
            spf: AuthPolicy::RejectFail,
            ..SpamFilter::DISABLED
        };
        for result in [AuthResult::Pass, AuthResult::None, AuthResult::Neutral] {
            assert_eq!(
                filter.evaluate(&results(result, AuthResult::Fail, SpamResult::Ham)),
                None
            );
        }
        for result in [AuthResult::Fail, AuthResult::SoftFail] {
            assert_eq!(
                filter.evaluate(&results(result, AuthResult::Pass, SpamResult::Ham)),
                Some(Violation::Spf(result))
            );
        }
    }

    #[test]
    fn require_pass_filters_everything_else() {
        let filter = SpamFilter {
            dmarc: AuthPolicy::RequirePass,
            ..SpamFilter::DISABLED
        };
        assert_eq!(
            filter.evaluate(&results(
                AuthResult::Fail,
                AuthResult::Pass,
                SpamResult::Ham
            )),
            None
        );
        for result in [AuthResult::None, AuthResult::TempError, AuthResult::Fail] {
            assert_eq!(
                filter.evaluate(&results(AuthResult::Pass, result, SpamResult::Ham)),
                Some(Violation::Dmarc(result))
            );
        }
    }

    #[test]
    fn spam_levels() {
        let filter = |policy| SpamFilter {
            spam: policy,
            ..SpamFilter::DISABLED
        };
        let with = |result| results(AuthResult::None, AuthResult::None, result);
        let reject_spam = filter(SpamPolicy::RejectSpam);
        let reject_suspicious = filter(SpamPolicy::RejectSuspicious);
        assert_eq!(reject_spam.evaluate(&with(SpamResult::Suspicious)), None);
        assert_eq!(
            reject_spam.evaluate(&with(SpamResult::Spam)),
            Some(Violation::Spam(SpamResult::Spam))
        );
        assert_eq!(
            reject_suspicious.evaluate(&with(SpamResult::Suspicious)),
            Some(Violation::Spam(SpamResult::Suspicious))
        );
        assert_eq!(reject_suspicious.evaluate(&with(SpamResult::Ham)), None);
    }

    #[test]
    fn combined_checks_report_the_first_violation() {
        let filter = SpamFilter {
            spf: AuthPolicy::RequirePass,
            dmarc: AuthPolicy::RequirePass,
            spam: SpamPolicy::RejectSpam,
            action: FilterAction::Reject,
        };
        assert_eq!(
            filter.evaluate(&results(
                AuthResult::Pass,
                AuthResult::Pass,
                SpamResult::Ham
            )),
            None
        );
        assert_eq!(
            filter.evaluate(&results(
                AuthResult::Pass,
                AuthResult::Fail,
                SpamResult::Spam
            )),
            Some(Violation::Dmarc(AuthResult::Fail))
        );
        assert_eq!(
            filter.evaluate(&results(
                AuthResult::SoftFail,
                AuthResult::Fail,
                SpamResult::Spam
            )),
            Some(Violation::Spf(AuthResult::SoftFail))
        );
    }
}

//! Reads the results of the checks that rspamd writes into a mail.
//!
//! This relies on rspamd removing foreign copies of the headers it sets (the
//! default for `authentication-results`, `x-rspamd-action` and the spam flag),
//! otherwise the sender could claim any result. Only the topmost occurrence of
//! a header is read. `X-Rspamd-Action` needs `extended_spam_headers = true`,
//! and rspamd leaves it out for mails of authenticated users and local
//! networks. A missing spam result counts as ham, a missing SPF or DMARC
//! result as [`AuthResult::None`].

use crate::interface::{AuthResult, CheckResults, SpamResult};
use mail_parser::{HeaderName, Message};

const AUTHENTICATION_RESULTS_HEADER: &str = "Authentication-Results";
const ACTION_HEADER: &str = "X-Rspamd-Action";
const SPAM_FLAG_HEADER: &str = "X-Spam";

pub fn parse_check_results(message: &Message) -> CheckResults {
    let headers = message.headers();
    let first = |name: &'static str| -> Option<String> {
        let header = headers.all(HeaderName::from(name)).next()?;
        let text = String::from_utf8_lossy(header.raw_value());
        Some(text.split_whitespace().collect::<Vec<_>>().join(" "))
    };

    let mut spf = AuthResult::None;
    let mut dmarc = AuthResult::None;
    let mut dmarc_domain = None;
    if let Some(value) = first(AUTHENTICATION_RESULTS_HEADER) {
        for MethodResult {
            method,
            result,
            header_from,
        } in authentication_results(&value)
        {
            match method.as_str() {
                "spf" => spf = result,
                "dmarc" => {
                    dmarc = result;
                    dmarc_domain = header_from;
                }
                _ => {}
            }
        }
    }

    let by_action = first(ACTION_HEADER)
        .map(|action| spam_result_of_action(&action))
        .unwrap_or_default();
    let by_flag = match first(SPAM_FLAG_HEADER) {
        Some(flag) if flag.eq_ignore_ascii_case("yes") => SpamResult::Spam,
        _ => SpamResult::Ham,
    };

    CheckResults {
        spf,
        dmarc,
        dmarc_domain,
        spam: by_action.max(by_flag),
    }
}

/// One `method=result` entry of `Authentication-Results`.
#[derive(Debug, PartialEq, Eq)]
struct MethodResult {
    method: String,
    result: AuthResult,
    /// The `header.from` property: the `From` domain that was checked.
    header_from: Option<String>,
}

fn spam_result_of_action(action: &str) -> SpamResult {
    match action.trim().to_ascii_lowercase().as_str() {
        "no action" => SpamResult::Ham,
        "greylist" | "soft reject" => SpamResult::Suspicious,
        "add header" | "rewrite subject" | "reject" | "discard" | "quarantine" => SpamResult::Spam,
        _ => SpamResult::Suspicious,
    }
}

fn auth_result(value: &str) -> AuthResult {
    match value.to_ascii_lowercase().as_str() {
        "pass" => AuthResult::Pass,
        "fail" => AuthResult::Fail,
        "softfail" => AuthResult::SoftFail,
        "neutral" => AuthResult::Neutral,
        "none" => AuthResult::None,
        "temperror" => AuthResult::TempError,
        _ => AuthResult::PermError,
    }
}

/// Splits an `Authentication-Results` value (RFC 8601) into its
/// `method=result` entries. Comments are removed.
fn authentication_results(value: &str) -> Vec<MethodResult> {
    let mut parts = vec![String::new()];
    let mut depth = 0usize;
    let mut quoted = false;
    for c in value.chars() {
        match c {
            '"' if depth == 0 => {
                quoted = !quoted;
                parts.last_mut().unwrap().push(c);
            }
            '(' if !quoted => depth += 1,
            ')' if !quoted && depth > 0 => depth -= 1,
            ';' if !quoted && depth == 0 => parts.push(String::new()),
            _ if depth == 0 => parts.last_mut().unwrap().push(c),
            _ => {}
        }
    }

    let mut results: Vec<MethodResult> = Vec::new();
    for part in parts.iter().skip(1) {
        let Some((method, rest)) = part.split_once('=') else {
            continue;
        };
        let mut words = rest.split_whitespace();
        let Some(result) = words.next() else {
            continue;
        };
        let header_from = words
            .filter_map(|word| word.split_once('='))
            .find(|(property, _)| property.eq_ignore_ascii_case("header.from"))
            .map(|(_, domain)| domain.trim_matches('"').to_string());
        let method = method.trim().to_ascii_lowercase();
        if !results.iter().any(|known| known.method == method) {
            results.push(MethodResult {
                method,
                result: auth_result(result),
                header_from,
            });
        }
    }
    results
}

#[cfg(test)]
mod tests {
    use super::*;
    use mail_parser::MessageParser;

    fn parse(headers: &str) -> CheckResults {
        let raw = format!("{headers}From: a@b.c\n\nx");
        parse_check_results(&MessageParser::new().parse(raw.as_bytes()).unwrap())
    }

    #[test]
    fn no_headers_means_no_results() {
        assert_eq!(parse(""), CheckResults::default());
        assert_eq!(CheckResults::default().spf, AuthResult::None);
        assert_eq!(CheckResults::default().spam, SpamResult::Ham);
    }

    #[test]
    fn reads_spf_and_dmarc_from_authentication_results() {
        let results = parse(
            "Authentication-Results: mx.qed-verein.de;\n\
\tdkim=pass header.d=example.org;\n\
\tspf=softfail (mx: domain of a@example.org; does not designate 1.2.3.4) smtp.mailfrom=a@example.org;\n\
\tdmarc=pass (policy=none) header.from=example.org\n",
        );
        assert_eq!(results.spf, AuthResult::SoftFail);
        assert_eq!(results.dmarc, AuthResult::Pass);
        assert_eq!(results.dmarc_domain.as_deref(), Some("example.org"));
    }

    #[test]
    fn dmarc_domain_is_only_read_from_the_dmarc_result() {
        let results = parse(
            "Authentication-Results: mx; spf=pass header.from=evil.org; \
             dmarc=pass (header.from=comment.org) policy.x=1 HEADER.FROM=\"example.org\"\n",
        );
        assert_eq!(results.dmarc_domain.as_deref(), Some("example.org"));
        let results = parse("Authentication-Results: mx; dmarc=pass\n");
        assert_eq!(results.dmarc, AuthResult::Pass);
        assert_eq!(results.dmarc_domain, None);
    }

    #[test]
    fn handles_quoted_reasons_and_missing_methods() {
        let results = parse(
            "Authentication-Results: mx; dmarc=fail reason=\"a;b (c\" header.from=x.org (policy=reject)\n",
        );
        assert_eq!(results.spf, AuthResult::None);
        assert_eq!(results.dmarc, AuthResult::Fail);
    }

    #[test]
    fn malformed_authentication_results_do_not_panic() {
        for value in [
            "",
            ";",
            ";;;",
            "=",
            "mx; =",
            "mx; spf=",
            "mx; spf= ;dmarc",
            "((((",
            "))))",
            "mx; spf=pass (unclosed",
            "mx; spf=\"unclosed; dmarc=pass",
            "mx; (\"; spf=pass",
            "mx; spf=pass))); dmarc=fail",
            "äöü; spf=päss",
        ] {
            authentication_results(value);
            parse(&format!("Authentication-Results: {value}\n"));
        }
        assert_eq!(
            parse("Authentication-Results: mx; spf=pass))); dmarc=fail\n").dmarc,
            AuthResult::Fail
        );
        assert_eq!(
            parse("Authentication-Results: mx; spf=pass (unclosed; dmarc=fail\n").dmarc,
            AuthResult::None
        );

        let raw = b"Authentication-Results: mx; spf=\xff\xfe pass; dmarc=\xff\nFrom: a@b.c\n\nx";
        parse_check_results(&MessageParser::new().parse(&raw[..]).unwrap());
    }

    #[test]
    fn first_result_per_method_wins() {
        let results = parse("Authentication-Results: mx; spf=fail; spf=pass\n");
        assert_eq!(results.spf, AuthResult::Fail);
    }

    #[test]
    fn unknown_results_are_errors() {
        let results = parse("Authentication-Results: mx; spf=weird; dmarc=temperror\n");
        assert_eq!(results.spf, AuthResult::PermError);
        assert_eq!(results.dmarc, AuthResult::TempError);
    }

    #[test]
    fn reads_the_spam_result() {
        let action = |value: &str| parse(&format!("X-Rspamd-Action: {value}\n")).spam;
        assert_eq!(action("no action"), SpamResult::Ham);
        assert_eq!(action("greylist"), SpamResult::Suspicious);
        assert_eq!(action("add header"), SpamResult::Spam);
        assert_eq!(action("something new"), SpamResult::Suspicious);
        assert_eq!(parse("X-Spam: Yes\n").spam, SpamResult::Spam);
        assert_eq!(
            parse("X-Rspamd-Action: no action\nX-Spam: Yes\n").spam,
            SpamResult::Spam
        );
    }
}

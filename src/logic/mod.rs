use crate::idents::IDENT_LENGTH;
use crate::interface::{CheckResults, FilterAction, MailAddress, Mailinglist, Violation};
use mail_parser::{HeaderName, Mailbox, Message};

mod rspamd;

/// Header that marks mails we already forwarded for a list, to detect loops.
pub const LIST_MARKER_HEADER: &str = "X-Qedlists-List";

/// Maximum length of the local part of an address (RFC 5321).
const MAX_LOCAL_PART_LENGTH: usize = 64;

/// A mail that has been received for a list, reduced to what the logic needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncomingMail {
    /// The sender of the SMTP transaction (`Return-Path`).
    pub envelope_from: MailAddress,
    /// The recipient of the SMTP transaction (`Delivered-To`), possibly with ident.
    pub recipient: MailAddress,
    pub from: MailAddress,
    pub reply_to: Vec<MailAddress>,
    /// Lists (see [`list_id`]) that already forwarded this mail.
    pub processed_by: Vec<String>,
    /// The results of the SPF, DMARC and spam checks done by rspamd.
    pub checks: CheckResults,
}

/// The part of a mail we need to remember to be able to reply to it later.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredOriginal {
    pub list: String,
    pub reply_to: Vec<MailAddress>,
}

#[derive(Debug, PartialEq, Eq, Clone)]
pub struct Forward {
    pub from: MailAddress,
    /// The addresses shown in the `To` header.
    pub to: Vec<MailAddress>,
    /// The addresses the mail is delivered to (SMTP envelope). Never shown in
    /// a header, so receivers do not see each other.
    pub recipients: Vec<MailAddress>,
    pub reply_to: Vec<MailAddress>,
    pub x_original_from: MailAddress,
    /// If set, the original has to be stored and the resulting ident has to be
    /// added to `from`.
    pub remember: Option<StoredOriginal>,
}

#[derive(Debug, PartialEq, Eq, Clone)]
pub enum Action {
    Forward(Forward),
    HoldForModeration {
        moderators: Vec<MailAddress>,
        reason: ModerationReason,
    },
    Reject(RejectReason),
}

#[derive(Debug, PartialEq, Eq, Clone, thiserror::Error)]
pub enum RejectReason {
    #[error("Ident used on a list that does not support replies")]
    IdentOnListWithoutReplies,
    #[error("Unknown ident")]
    UnknownIdent,
    #[error("Ident belongs to another list")]
    IdentOfOtherList,
    #[error("Mail was already forwarded by this list")]
    Loop,
    #[error("Address of the list is too long to add an ident")]
    AddressTooLong,
    #[error("Mail filtered by the list's spam filter: {0}")]
    SpamFilter(Violation),
}

#[derive(Debug, PartialEq, Eq, Clone, thiserror::Error)]
pub enum ModerationReason {
    #[error("Invalid replier: {0}")]
    InvalidReplier(MailAddress),
    #[error("Invalid sender: {0}")]
    InvalidSender(MailAddress),
    #[error("Mail filtered by the list's spam filter: {0}")]
    SpamFilter(Violation),
}

#[derive(Debug, PartialEq, Eq, Clone, thiserror::Error)]
pub enum ProcessingError {
    #[error("Missing from header")]
    MissingFrom,
    #[error("Multiple from header entries")]
    MultipleFrom,
    #[error("Missing or invalid Return-Path header (envelope sender)")]
    MissingEnvelopeFrom,
    #[error("Missing or invalid Delivered-To header (envelope recipient)")]
    MissingRecipient,
}

/// Identifies a list in stored originals and loop markers.
pub fn list_id(list: &impl Mailinglist) -> String {
    list.address().address().to_ascii_lowercase()
}

fn to_mail_address(mbox: Mailbox) -> Option<MailAddress> {
    let address = mbox.address()?;
    MailAddress::with_name(mbox.name().unwrap_or_default(), address).ok()
}

/// Strips whitespace and the angle brackets of envelope headers like `<a@b>`.
fn envelope_text(raw: &[u8]) -> Option<&str> {
    let text = std::str::from_utf8(raw).ok()?.trim();
    let text = text
        .strip_prefix('<')
        .and_then(|t| t.strip_suffix('>'))
        .unwrap_or(text);
    Some(text.trim())
}

impl IncomingMail {
    /// Extracts everything we need from a mail as written by dovecot. The
    /// topmost `Return-Path` and `Delivered-To` are the ones dovecot added.
    pub fn parse(message: &Message) -> Result<Self, ProcessingError> {
        let headers = message.headers();
        let mut from_iter = headers
            .from()
            .ok_or(ProcessingError::MissingFrom)?
            .mailboxes()
            .filter_map(to_mail_address);
        let from = from_iter.next().ok_or(ProcessingError::MissingFrom)?;
        if from_iter.next().is_some() {
            return Err(ProcessingError::MultipleFrom);
        }

        let reply_to = headers
            .reply_to()
            .map(|list| list.mailboxes().filter_map(to_mail_address).collect())
            .unwrap_or_default();

        let processed_by = headers
            .all(HeaderName::from(LIST_MARKER_HEADER))
            .filter_map(|header| std::str::from_utf8(header.raw_value()).ok())
            .map(|value| value.trim().to_ascii_lowercase())
            .collect();

        let first_envelope = |name: HeaderName| {
            let header = headers.all(name).next()?;
            envelope_text(header.raw_value())
        };
        let recipient = first_envelope(HeaderName::DeliveredTo)
            .and_then(|text| MailAddress::parse_with_ident(text).ok())
            .ok_or(ProcessingError::MissingRecipient)?;
        let envelope_from = first_envelope(HeaderName::ReturnPath)
            .and_then(|text| MailAddress::new(text).ok())
            .ok_or(ProcessingError::MissingEnvelopeFrom)?;

        Ok(Self {
            envelope_from,
            recipient,
            from,
            reply_to,
            processed_by,
            checks: rspamd::parse_check_results(message),
        })
    }
}

/// sans-io shaped state machine that handles the logic
pub struct Forwarder;

impl Forwarder {
    /// Decides what to do with a mail received for `list`. `original` is the
    /// stored original for the ident in `mail.recipient`, if there is one.
    pub fn process(
        list: &impl Mailinglist,
        mail: &IncomingMail,
        original: Option<&StoredOriginal>,
    ) -> Action {
        let list_id = list_id(list);
        if mail.processed_by.contains(&list_id) {
            return Action::Reject(RejectReason::Loop);
        }
        if let Some(violation) = list.spam_filter().evaluate(&mail.checks) {
            return match list.spam_filter().action {
                FilterAction::Hold => Self::hold(list, ModerationReason::SpamFilter(violation)),
                FilterAction::Reject => Action::Reject(RejectReason::SpamFilter(violation)),
            };
        }
        if !list.allows_sender(&mail.envelope_from) {
            return Self::hold(
                list,
                ModerationReason::InvalidSender(mail.envelope_from.clone()),
            );
        }
        let ident = mail.recipient.ident();
        if ident.is_some() && !list.supports_replies() {
            return Action::Reject(RejectReason::IdentOnListWithoutReplies);
        }

        let from_with =
            |display_name: String| list.from_address().set_display_name(Some(display_name));
        let forward = |from, to, recipients, reply_to, remember| {
            Action::Forward(Forward {
                from,
                to,
                recipients,
                reply_to,
                x_original_from: mail.from.clone(),
                remember,
            })
        };
        // Reply-To if set, otherwise From
        let reply_address = if mail.reply_to.is_empty() {
            vec![mail.from.clone()]
        } else {
            mail.reply_to.clone()
        };
        let forwarded_from = || from_with(list.displayname(&mail.from.attribution_name()));

        let list_to = || vec![list.public_address()];

        if !list.supports_replies() {
            let reply_to = if list.reply_to_original() {
                reply_address
            } else {
                vec![]
            };
            return forward(
                forwarded_from(),
                list_to(),
                list.receivers(),
                reply_to,
                None,
            );
        }

        if ident.is_none() {
            if list.from_address().local_part().len() + 1 + IDENT_LENGTH > MAX_LOCAL_PART_LENGTH {
                return Action::Reject(RejectReason::AddressTooLong);
            }
            // Replies go to a single Reply-To, otherwise to From.
            let reply_target = match mail.reply_to.as_slice() {
                [single] => single.clone(),
                _ => mail.from.clone(),
            };
            let name = mail.from.attribution_name_replying_to(&reply_target);
            let remember = StoredOriginal {
                list: list_id,
                reply_to: vec![reply_target],
            };
            return forward(
                from_with(list.displayname(&name)),
                list_to(),
                list.receivers(),
                vec![],
                Some(remember),
            );
        }

        if !list.allows_replier(&mail.envelope_from) {
            return Self::hold(
                list,
                ModerationReason::InvalidReplier(mail.envelope_from.clone()),
            );
        }
        match original {
            None => Action::Reject(RejectReason::UnknownIdent),
            Some(original) if original.list != list_id => {
                Action::Reject(RejectReason::IdentOfOtherList)
            }
            Some(original) => forward(
                from_with(list.reply_displayname()),
                original.reply_to.clone(),
                original
                    .reply_to
                    .iter()
                    .cloned()
                    .chain(
                        list.receivers()
                            .into_iter()
                            .filter(|receiver| *receiver != mail.envelope_from),
                    )
                    .collect(),
                vec![],
                None,
            ),
        }
    }

    fn hold(list: &impl Mailinglist, reason: ModerationReason) -> Action {
        Action::HoldForModeration {
            moderators: list.moderators(),
            reason: reason,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::interface::mock::MockMailinglist;
    use crate::interface::{AuthPolicy, AuthResult, SpamFilter, SpamPolicy, SpamResult};
    use mail_parser::MessageParser;

    fn addr(address: &str) -> MailAddress {
        MailAddress::parse_with_ident(address).unwrap()
    }

    fn mail(envelope_from: &str, recipient: &str) -> IncomingMail {
        IncomingMail {
            envelope_from: addr(envelope_from),
            recipient: addr(recipient),
            from: MailAddress::with_name("Max Muster", envelope_from).unwrap(),
            reply_to: vec![],
            processed_by: vec![],
            checks: CheckResults::default(),
        }
    }

    fn forward(action: Action) -> Forward {
        match action {
            Action::Forward(forward) => forward,
            other => panic!("expected forward, got {other:?}"),
        }
    }

    fn addresses(list: &[MailAddress]) -> Vec<String> {
        list.iter().map(MailAddress::address).collect()
    }

    // Scenario 2 and 6: someone writes to the Vorstand
    #[test]
    fn new_request_to_function_list() {
        let list = MockMailinglist::vorstand();
        let incoming = mail("max@example.org", "vorstand@qed-verein.de");
        let forward = forward(Forwarder::process(&list, &incoming, None));

        assert_eq!(forward.from.address(), "vorstand@qed-verein.de");
        assert_eq!(
            forward.from.display_name(),
            Some("Max Muster (max [at] example.org) via QED-Vorstand")
        );
        assert_eq!(addresses(&forward.to), ["vorstand@qed-verein.de"]);
        assert_eq!(
            addresses(&forward.recipients),
            ["v1@qed-verein.de", "v2@qed-verein.de"]
        );
        assert!(forward.reply_to.is_empty());
        assert_eq!(forward.x_original_from, incoming.from);
        let remembered = forward.remember.unwrap();
        assert_eq!(remembered.list, "vorstand@qed-verein.de");
        assert_eq!(addresses(&remembered.reply_to), ["max@example.org"]);
    }

    #[test]
    fn new_request_remembers_reply_to_and_shows_it() {
        let list = MockMailinglist::vorstand();
        let mut incoming = mail("max@example.org", "vorstand@qed-verein.de");
        incoming.reply_to = vec![addr("a@example.org")];
        let forward = forward_of(&list, &incoming);
        assert_eq!(
            forward.from.display_name(),
            Some("Max Muster (max [at] example.org -> a [at] example.org) via QED-Vorstand")
        );
        assert_eq!(
            addresses(&forward.remember.unwrap().reply_to),
            ["a@example.org"]
        );
    }

    #[test]
    fn new_request_with_reply_to_equal_to_from_looks_as_usual() {
        let list = MockMailinglist::vorstand();
        let mut incoming = mail("max@example.org", "vorstand@qed-verein.de");
        incoming.reply_to = vec![MailAddress::with_name("Other", "MAX@example.org").unwrap()];
        let forward = forward_of(&list, &incoming);
        assert_eq!(
            forward.from.display_name(),
            Some("Max Muster (max [at] example.org) via QED-Vorstand")
        );
    }

    #[test]
    fn new_request_with_multiple_reply_to_replies_to_from() {
        let list = MockMailinglist::vorstand();
        let mut incoming = mail("max@example.org", "vorstand@qed-verein.de");
        incoming.reply_to = vec![addr("a@example.org"), addr("b@example.org")];
        let forward = forward_of(&list, &incoming);
        assert_eq!(
            forward.from.display_name(),
            Some("Max Muster (max [at] example.org) via QED-Vorstand")
        );
        assert_eq!(
            addresses(&forward.remember.unwrap().reply_to),
            ["max@example.org"]
        );
    }

    // Scenario 1 and 5: a member of the Vorstand answers
    #[test]
    fn reply_goes_to_original_and_copies_the_others() {
        let list = MockMailinglist::vorstand();
        let incoming = mail("v1@qed-verein.de", "vorstand+abc@qed-verein.de");
        let original = StoredOriginal {
            list: "vorstand@qed-verein.de".into(),
            reply_to: vec![addr("max@example.org")],
        };
        let forward = forward(Forwarder::process(&list, &incoming, Some(&original)));

        assert_eq!(forward.from.address(), "vorstand@qed-verein.de");
        assert_eq!(forward.from.display_name(), Some("QED-Vorstand"));
        assert_eq!(addresses(&forward.to), ["max@example.org"]);
        assert_eq!(
            addresses(&forward.recipients),
            ["max@example.org", "v2@qed-verein.de"]
        );
        assert!(forward.remember.is_none());
    }

    #[test]
    fn reply_by_non_replier_is_held() {
        let list = MockMailinglist::vorstand();
        let incoming = mail("evil@example.org", "vorstand+abc@qed-verein.de");
        let original = StoredOriginal {
            list: "vorstand@qed-verein.de".into(),
            reply_to: vec![addr("max@example.org")],
        };
        assert_eq!(
            Forwarder::process(&list, &incoming, Some(&original)),
            Action::HoldForModeration {
                moderators: list.moderators.clone(),
                reason: ModerationReason::InvalidReplier(addr("evil@example.org"))
            }
        );
    }

    #[test]
    fn reply_with_unknown_or_foreign_ident_is_rejected() {
        let list = MockMailinglist::vorstand();
        let incoming = mail("v1@qed-verein.de", "vorstand+abc@qed-verein.de");
        assert_eq!(
            Forwarder::process(&list, &incoming, None),
            Action::Reject(RejectReason::UnknownIdent)
        );
        let foreign = StoredOriginal {
            list: "orga@lists.qed-verein.de".into(),
            reply_to: vec![addr("max@example.org")],
        };
        assert_eq!(
            Forwarder::process(&list, &incoming, Some(&foreign)),
            Action::Reject(RejectReason::IdentOfOtherList)
        );
    }

    #[test]
    fn ident_on_list_without_replies_is_rejected() {
        let list = MockMailinglist::teilis();
        let incoming = mail(
            "orga@qed-verein.de",
            "wuerzburg27-teilis+abc@lists.qed-verein.de",
        );
        assert_eq!(
            Forwarder::process(&list, &incoming, None),
            Action::Reject(RejectReason::IdentOnListWithoutReplies)
        );
    }

    // Scenario 1: an orga writes to the teilis
    #[test]
    fn teilis_are_shown_the_list_as_sender() {
        let list = MockMailinglist::teilis();
        let incoming = mail(
            "orga@qed-verein.de",
            "wuerzburg27-teilis@lists.qed-verein.de",
        );
        let forward = forward(Forwarder::process(&list, &incoming, None));
        assert_eq!(forward.from.address(), "wuerzburg27@lists.qed-verein.de");
        assert_eq!(forward.from.display_name(), Some("Orgas Würzburg27"));
        assert_eq!(
            addresses(&forward.to),
            ["wuerzburg27-teilis@lists.qed-verein.de"]
        );
        assert_eq!(
            addresses(&forward.recipients),
            ["t1@qed-verein.de", "t2@qed-verein.de"]
        );
        assert!(forward.reply_to.is_empty());
        assert!(forward.remember.is_none());
    }

    #[test]
    fn unauthorized_sender_is_held() {
        let list = MockMailinglist::teilis();
        let incoming = mail(
            "teili@qed-verein.de",
            "wuerzburg27-teilis@lists.qed-verein.de",
        );
        assert!(matches!(
            Forwarder::process(&list, &incoming, None),
            Action::HoldForModeration { .. }
        ));
    }

    // Scenario 3: teilis talk to each other
    #[test]
    fn austausch_shows_the_sender() {
        let list = MockMailinglist::austausch();
        let incoming = mail(
            "t1@qed-verein.de",
            "wuerzburg27-austausch@lists.qed-verein.de",
        );
        let forward = forward(Forwarder::process(&list, &incoming, None));
        assert_eq!(
            forward.from.address(),
            "wuerzburg27-austausch@lists.qed-verein.de"
        );
        assert_eq!(
            forward.from.display_name(),
            Some("Max Muster (t1 [at] qed-verein.de) via Würzburg27")
        );
        assert!(forward.reply_to.is_empty());
    }

    // Scenario 4: legacy lists set the original as Reply-To
    #[test]
    fn legacy_list_sets_reply_to() {
        let list = MockMailinglist::legacy();
        let mut incoming = mail("vorstand@qed-verein.de", "newsletter@lists.qed-verein.de");
        let forward = forward(Forwarder::process(&list, &incoming.clone(), None));
        assert_eq!(forward.from.address(), "no-reply@qed-verein.de");
        assert_eq!(
            forward.from.display_name(),
            Some("Max Muster (vorstand [at] qed-verein.de)")
        );
        assert_eq!(addresses(&forward.reply_to), ["vorstand@qed-verein.de"]);

        incoming.reply_to = vec![addr("other@example.org")];
        let forward = forward_of(&list, &incoming);
        assert_eq!(addresses(&forward.reply_to), ["other@example.org"]);
    }

    fn forward_of(list: &MockMailinglist, incoming: &IncomingMail) -> Forward {
        forward(Forwarder::process(list, incoming, None))
    }

    #[test]
    fn mails_already_forwarded_by_the_list_are_rejected() {
        let list = MockMailinglist::vorstand();
        let mut incoming = mail("max@example.org", "vorstand@qed-verein.de");
        incoming.processed_by = vec!["vorstand@qed-verein.de".into()];
        assert_eq!(
            Forwarder::process(&list, &incoming, None),
            Action::Reject(RejectReason::Loop)
        );
    }

    fn failing_checks() -> CheckResults {
        CheckResults {
            spf: AuthResult::Fail,
            dmarc: AuthResult::Pass,
            spam: SpamResult::Spam,
        }
    }

    #[test]
    fn mails_violating_the_spam_filter_are_held() {
        let mut list = MockMailinglist::vorstand();
        list.spam_filter = SpamFilter {
            spf: AuthPolicy::RejectFail,
            ..SpamFilter::DISABLED
        };
        let mut incoming = mail("max@example.org", "vorstand@qed-verein.de");
        incoming.checks = failing_checks();
        assert_eq!(
            Forwarder::process(&list, &incoming, None),
            Action::HoldForModeration {
                moderators: list.moderators(),
                reason: ModerationReason::SpamFilter(Violation::Spf(AuthResult::Fail))
            }
        );
    }

    #[test]
    fn mails_violating_the_spam_filter_can_be_rejected() {
        let mut list = MockMailinglist::vorstand();
        list.spam_filter = SpamFilter {
            dmarc: AuthPolicy::RequirePass,
            spam: SpamPolicy::RejectSpam,
            action: FilterAction::Reject,
            ..SpamFilter::DISABLED
        };
        let mut incoming = mail("max@example.org", "vorstand@qed-verein.de");
        incoming.checks = failing_checks();
        assert_eq!(
            Forwarder::process(&list, &incoming, None),
            Action::Reject(RejectReason::SpamFilter(Violation::Spam(SpamResult::Spam)))
        );
    }

    #[test]
    fn spam_filter_only_applies_to_enabled_checks() {
        let list = MockMailinglist::vorstand();
        let mut incoming = mail("max@example.org", "vorstand@qed-verein.de");
        incoming.checks = failing_checks();
        forward_of(&list, &incoming);
    }

    #[test]
    fn missing_results_do_not_pass_a_strict_filter() {
        let mut list = MockMailinglist::vorstand();
        list.spam_filter = SpamFilter::default();
        let incoming = mail("max@example.org", "vorstand@qed-verein.de");
        assert!(matches!(
            Forwarder::process(&list, &incoming, None),
            Action::HoldForModeration { .. }
        ));
    }

    #[test]
    fn parses_rspamd_results() {
        let message = MessageParser::new()
            .parse(
                b"Return-Path: <a@b.c>\nDelivered-To: l@b.c\nFrom: a@b.c\n\
Authentication-Results: mx; spf=pass; dmarc=fail\nX-Rspamd-Action: add header\n\nx",
            )
            .unwrap();
        assert_eq!(
            IncomingMail::parse(&message).unwrap().checks,
            CheckResults {
                spf: AuthResult::Pass,
                dmarc: AuthResult::Fail,
                spam: SpamResult::Spam,
            }
        );
    }

    #[test]
    fn too_long_list_address_is_rejected() {
        let mut list = MockMailinglist::vorstand();
        let local = "x".repeat(60);
        list.from_address = MailAddress::new(&format!("{local}@qed-verein.de")).unwrap();
        let incoming = mail("max@example.org", "vorstand@qed-verein.de");
        assert_eq!(
            Forwarder::process(&list, &incoming, None),
            Action::Reject(RejectReason::AddressTooLong)
        );
    }

    const DOVECOT_MAIL: &[u8] = b"Return-Path: <root@postfix.test>\n\
Delivered-To: foo+bar@qed-verein.de\n\
Received: from postfix.test by x with LMTP\n\
FROM: Me <me@localhost>\n\
Reply-To: a@example.org, B <b@example.org>\n\
TO: foo+bar@qed-verein.de\n\
X-Qedlists-List: Foo@qed-verein.de\n\
Delivered-To: other@example.org\n\
\n\
Hi\n";

    #[test]
    fn parses_mails_written_by_dovecot() {
        let message = MessageParser::new().parse(DOVECOT_MAIL).unwrap();
        let mail = IncomingMail::parse(&message).unwrap();
        assert_eq!(mail.envelope_from.address(), "root@postfix.test");
        assert_eq!(mail.recipient.address(), "foo@qed-verein.de");
        assert_eq!(mail.recipient.ident(), Some("bar"));
        assert_eq!(mail.from.display_name(), Some("Me"));
        assert_eq!(mail.from.address(), "me@localhost");
        assert_eq!(
            addresses(&mail.reply_to),
            ["a@example.org", "b@example.org"]
        );
        assert_eq!(mail.processed_by, ["foo@qed-verein.de"]);
    }

    #[test]
    fn parse_reports_missing_headers() {
        let parse = |raw: &[u8]| {
            let message = MessageParser::new().parse(raw).unwrap();
            IncomingMail::parse(&message)
        };
        assert_eq!(
            parse(b"Return-Path: <a@b.c>\nDelivered-To: l@b.c\n\nx"),
            Err(ProcessingError::MissingFrom)
        );
        assert_eq!(
            parse(b"Return-Path: <a@b.c>\nDelivered-To: l@b.c\nFrom: a@b.c, d@e.f\n\nx"),
            Err(ProcessingError::MultipleFrom)
        );
        assert_eq!(
            parse(b"Return-Path: <>\nDelivered-To: l@b.c\nFrom: a@b.c\n\nx"),
            Err(ProcessingError::MissingEnvelopeFrom)
        );
        assert_eq!(
            parse(b"Return-Path: <a@b.c>\nFrom: a@b.c\n\nx"),
            Err(ProcessingError::MissingRecipient)
        );
    }
}

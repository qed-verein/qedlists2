use crate::interface::{
    Access, AuthResult, CheckResults, MailAddress, Mailinglist, Policy, SpamResult, Unaccepted,
};
use mail_parser::{HeaderName, Mailbox, Message};

mod rspamd;

/// Header that marks mails we already forwarded for a list, to detect loops.
pub const LIST_MARKER_HEADER: &str = "X-Qedlists-List";

/// Length of the idents that are added to the address of a list, see
/// [`Forward::add_ident`].
pub const IDENT_LENGTH: usize = 12;

/// Maximum length of the local part of an address (RFC 5321).
const MAX_LOCAL_PART_LENGTH: usize = 64;

/// A mail that has been received for a list, reduced to what the logic needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncomingMail {
    /// The sender of the SMTP transaction (`Return-Path`). `None` for the
    /// empty sender (`<>`) of bounces and other delivery notifications.
    pub envelope_from: Option<MailAddress>,
    /// The recipient of the SMTP transaction (`Delivered-To`), possibly with ident.
    pub recipient: MailAddress,
    pub from: MailAddress,
    pub reply_to: Vec<MailAddress>,
    /// Markers (see [`list_marker`]) of the lists that already forwarded this mail.
    pub processed_by: Vec<String>,
    /// The results of the SPF, DMARC and spam checks done by rspamd.
    pub checks: CheckResults,
    /// Whether the mail was sent automatically (auto-reply, out of office,
    /// bulk mail, ...), see [`is_automatic`].
    pub automatic: bool,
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
    /// added with [`Forward::add_ident`].
    pub remember: Option<StoredOriginal>,
    /// Send with the empty envelope sender instead of the owner, because the
    /// mail itself came with one (a bounce). Bounces of it are then dropped
    /// instead of coming back to the list.
    pub null_sender: bool,
    /// A reply via ident. It goes to the original sender, mostly someone
    /// outside of the list, so it should look like a personal mail from the
    /// list's address: no `List-*` headers, no `Precedence: list` and no
    /// `X-Auto-Response-Suppress`.
    pub reply: bool,
}

impl Forward {
    /// Adds the ident of the stored original to `from`, and to the addresses
    /// in `to` that are `from`, i.e. the list itself. With the ident in both,
    /// "reply" and "reply all" go only to the ident, and not also to the list
    /// as a new mail. Other addresses in `to` are not ours, an ident there
    /// would make them undeliverable.
    pub fn add_ident(mut self, ident: &str) -> Self {
        let ident = Some(ident.to_string());
        self.to = self
            .to
            .into_iter()
            .map(|to| {
                if to == self.from {
                    to.set_ident(ident.clone())
                } else {
                    to
                }
            })
            .collect();
        self.from = self.from.set_ident(ident);
        self
    }
}

#[derive(Debug, PartialEq, Eq, Clone)]
pub enum Action {
    Forward(Forward),
    HoldForModeration {
        moderators: Vec<MailAddress>,
        reason: NotAccepted,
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
    #[error("Automatic mail (e.g. auto-reply) to a reply address")]
    AutomaticReply,
    #[error("{0} (the list does not hold mails for moderation)")]
    NotAccepted(NotAccepted),
}

/// Why the list's [`Policy`] does not accept a mail. Depending on
/// [`Policy::unaccepted`] it is held for moderation or rejected.
#[derive(Debug, PartialEq, Eq, Clone, thiserror::Error)]
pub enum NotAccepted {
    #[error("{0} may not send to the list")]
    UnknownSender(MailAddress),
    #[error("{0} may not reply on behalf of the list")]
    UnknownReplier(MailAddress),
    #[error("{address} could not be authenticated (DMARC: {dmarc:?})")]
    Unauthenticated {
        address: MailAddress,
        dmarc: AuthResult,
    },
    #[error("Classified as {0:?} by the spam filter")]
    Spam(SpamResult),
}

#[derive(Debug, PartialEq, Eq, Clone, thiserror::Error)]
pub enum ProcessingError {
    #[error("Missing or invalid From header")]
    MissingFrom,
    #[error("Multiple From headers or addresses")]
    MultipleFrom,
    #[error("Missing or invalid Return-Path header (envelope sender)")]
    MissingEnvelopeFrom,
    #[error("Missing or invalid Delivered-To header (envelope recipient)")]
    MissingRecipient,
}

/// Shows an envelope sender like in SMTP, `<>` for the empty one.
pub fn envelope_display(sender: &Option<MailAddress>) -> String {
    match sender {
        Some(address) => address.to_string(),
        None => "<>".to_string(),
    }
}

/// Marks mails forwarded by `list` (see [`LIST_MARKER_HEADER`]) and identifies
/// it in `List-Id`: `<id>.<domain>`, as RFC 2919 wants it.
pub fn list_marker(list: &impl Mailinglist) -> String {
    format!("{}.{}", list.id(), list.address().domain())
}

fn to_mail_address(mbox: Mailbox) -> Option<MailAddress> {
    let address = mbox.address()?;
    MailAddress::with_name(mbox.name().unwrap_or_default(), address).ok()
}

/// Strips whitespace and the angle brackets of envelope headers like `<a@b>`.
pub fn envelope_text(raw: &[u8]) -> Option<&str> {
    let text = std::str::from_utf8(raw).ok()?.trim();
    let text = text
        .strip_prefix('<')
        .and_then(|t| t.strip_suffix('>'))
        .unwrap_or(text);
    Some(text.trim())
}

/// Whether the headers mark the mail as sent automatically rather than by a
/// person. See Design.md for details.
pub fn is_automatic(message: &Message) -> bool {
    let headers = message.headers();
    let values = |name: &'static str| {
        headers
            .all(name)
            .map(|header| String::from_utf8_lossy(header.raw_value()).to_ascii_lowercase())
    };
    // The value may carry parameters or a comment: `auto-replied; owner-email=...`
    let token = |value: &str| {
        value
            .split([';', '('])
            .next()
            .unwrap_or_default()
            .trim()
            .to_string()
    };
    values("Auto-Submitted").any(|value| token(&value) != "no")
        || ["X-Autoreply", "X-Autorespond", "X-Autogenerated"]
            .iter()
            .any(|name| {
                values(name).any(|value| !matches!(token(&value).as_str(), "no" | "false" | "0"))
            })
        || values("Precedence")
            .any(|value| matches!(token(&value).as_str(), "bulk" | "junk" | "list"))
}

impl IncomingMail {
    /// Extracts everything we need from a mail as written by dovecot. The
    /// topmost `Return-Path` and `Delivered-To` are the ones dovecot added.
    /// `authserv_id`: see [`rspamd::parse_check_results`].
    pub fn parse(message: &Message, authserv_id: Option<&str>) -> Result<Self, ProcessingError> {
        let headers = message.headers();
        // Only one `From` header is allowed (RFC 5322). Several could confuse
        // some checks, so we reject them out of hand.
        if headers.all(HeaderName::From).count() > 1 {
            return Err(ProcessingError::MultipleFrom);
        }
        // Counted before parsing, so an invalid second author is not ignored.
        let mut from_iter = headers
            .from()
            .ok_or(ProcessingError::MissingFrom)?
            .mailboxes();
        let from = from_iter.next().ok_or(ProcessingError::MissingFrom)?;
        if from_iter.next().is_some() {
            return Err(ProcessingError::MultipleFrom);
        }
        let from = to_mail_address(from).ok_or(ProcessingError::MissingFrom)?;

        let reply_to = headers
            .reply_to()
            .map(|list| list.mailboxes().filter_map(to_mail_address).collect())
            .unwrap_or_default();

        let processed_by = headers
            .all(HeaderName::from(LIST_MARKER_HEADER))
            .filter_map(|header| std::str::from_utf8(header.raw_value()).ok())
            .map(|value| value.trim().to_string())
            .collect();

        let first_envelope = |name: HeaderName| {
            let header = headers.all(name).next()?;
            envelope_text(header.raw_value())
        };
        let recipient = first_envelope(HeaderName::DeliveredTo)
            .and_then(|text| MailAddress::parse_with_ident(text).ok())
            .ok_or(ProcessingError::MissingRecipient)?;
        // `<>` is the empty sender of bounces, not a missing one.
        let envelope_from = match first_envelope(HeaderName::ReturnPath) {
            Some("") => None,
            Some(text) => {
                Some(MailAddress::new(text).map_err(|_| ProcessingError::MissingEnvelopeFrom)?)
            }
            None => return Err(ProcessingError::MissingEnvelopeFrom),
        };

        Ok(Self {
            envelope_from,
            recipient,
            from,
            reply_to,
            processed_by,
            checks: rspamd::parse_check_results(message, authserv_id),
            automatic: is_automatic(message),
        })
    }
}

/// Checks whether `list` can be handled at all, independent of a mail. A list
/// that fails this should not be used: every mail would be rejected.
pub fn check_list(list: &impl Mailinglist) -> Result<(), String> {
    let local_part = list.address_from().local_part().len();
    if list.policy().repliers.is_some() && local_part + 1 + IDENT_LENGTH > MAX_LOCAL_PART_LENGTH {
        return Err(format!(
            "The address {} is too long to add an ident: the local part may have at most {} characters",
            list.address_from().address(),
            MAX_LOCAL_PART_LENGTH - 1 - IDENT_LENGTH
        ));
    }
    Ok(())
}

/// Decides what to do with a mail received for `list`. `original` is the
/// stored original for the ident in `mail.recipient`, if there is one. This
/// does no IO, the caller carries out the returned [`Action`].
pub fn decide(
    list: &impl Mailinglist,
    mail: &IncomingMail,
    original: Option<&StoredOriginal>,
) -> Action {
    let marker = list_marker(list);
    if mail
        .processed_by
        .iter()
        .any(|seen| seen.eq_ignore_ascii_case(&marker))
    {
        return Action::Reject(RejectReason::Loop);
    }
    let policy = list.policy();
    if policy.spam.is_violated_by(mail.checks.spam) {
        return unaccepted(&policy, NotAccepted::Spam(mail.checks.spam));
    }
    // A reply via ident goes to the (often external) original sender, so
    // an out-of-office of a list member must not be relayed there. This is
    // checked before sender and replier, so auto-replies from elsewhere
    // don't bother the moderators either.
    if mail.automatic && mail.recipient.ident().is_some() {
        return Action::Reject(RejectReason::AutomaticReply);
    }
    let ident = mail.recipient.ident();
    let access = match (ident, &policy.repliers) {
        (None, _) => check_access(&policy.senders, mail, NotAccepted::UnknownSender),
        (Some(_), None) => return Action::Reject(RejectReason::IdentOnListWithoutReplies),
        (Some(_), Some(repliers)) => check_access(repliers, mail, NotAccepted::UnknownReplier),
    };
    if let Err(reason) = access {
        return unaccepted(&policy, reason);
    }

    let from_with = |display_name: String| list.address_from().set_display_name(Some(display_name));
    let forward = |from, to, recipients, reply_to, remember| {
        Action::Forward(Forward {
            from,
            to,
            recipients,
            reply_to,
            x_original_from: mail.from.clone(),
            remember,
            null_sender: mail.envelope_from.is_none(),
            reply: original.is_some(),
        })
    };

    if policy.repliers.is_none() {
        // Reply-To if set, otherwise From
        let reply_to = match (list.reply_to_original(), mail.reply_to.is_empty()) {
            (false, _) => vec![],
            (true, true) => vec![mail.from.clone()],
            (true, false) => mail.reply_to.clone(),
        };
        return forward(
            from_with(list.displayname(&mail.from.attribution_name())),
            vec![list.public_address()],
            list.receivers(),
            reply_to,
            None,
        );
    }

    if ident.is_none() {
        // Also checked by `check_list`, a list that fails it should not get here.
        if check_list(list).is_err() {
            return Action::Reject(RejectReason::AddressTooLong);
        }
        // Replies go to a single Reply-To, otherwise to From.
        let reply_target = match mail.reply_to.as_slice() {
            [single] => single.clone(),
            _ => mail.from.clone(),
        };
        let name = mail.from.attribution_name_replying_to(&reply_target);
        let remember = StoredOriginal {
            list: list.id(),
            reply_to: vec![reply_target],
        };
        // The sending address, not the public one: the ident is added to it
        // in `to` as well, see `Forward::add_ident`.
        return forward(
            from_with(list.displayname(&name)),
            vec![list.address_from()],
            list.receivers(),
            vec![],
            Some(remember),
        );
    }

    match original {
        None => Action::Reject(RejectReason::UnknownIdent),
        Some(original) if !original.list.eq_ignore_ascii_case(&list.id()) => {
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
                        .filter(|receiver| *receiver != mail.from),
                )
                .collect(),
            vec![],
            None,
        ),
    }
}

/// Whether `access` admits the mail. [`Access::Only`] checks the `From`
/// address and the DMARC result for it. Only a `From` which was
/// authenticated by DMARC can be trusted.
fn check_access(
    access: &Access,
    mail: &IncomingMail,
    unknown: fn(MailAddress) -> NotAccepted,
) -> Result<(), NotAccepted> {
    let dmarc = mail.checks.dmarc_for(&mail.from);
    match access {
        Access::Everyone => Ok(()),
        Access::Only(allowed) if !allowed.contains(&mail.from) => Err(unknown(mail.from.clone())),
        Access::Only(_) if dmarc != AuthResult::Pass => Err(NotAccepted::Unauthenticated {
            address: mail.from.clone(),
            dmarc,
        }),
        Access::Only(_) => Ok(()),
    }
}

fn unaccepted(policy: &Policy, reason: NotAccepted) -> Action {
    match &policy.unaccepted {
        Unaccepted::Hold { moderators } => Action::HoldForModeration {
            moderators: moderators.clone(),
            reason,
        },
        Unaccepted::Reject => Action::Reject(RejectReason::NotAccepted(reason)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::interface::SpamPolicy;
    use crate::interface::mock::MockMailinglist;
    use mail_parser::MessageParser;

    fn addr(address: &str) -> MailAddress {
        MailAddress::parse_with_ident(address).unwrap()
    }

    fn mail(envelope_from: &str, recipient: &str) -> IncomingMail {
        let from = MailAddress::with_name("Max Muster", envelope_from).unwrap();
        IncomingMail {
            envelope_from: Some(addr(envelope_from)),
            recipient: addr(recipient),
            reply_to: vec![],
            processed_by: vec![],
            // `From` authenticated, no spam
            checks: CheckResults {
                spf: AuthResult::Pass,
                dmarc: AuthResult::Pass,
                dmarc_domain: Some(from.domain().to_string()),
                spam: SpamResult::Ham,
            },
            from,
            automatic: false,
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
        let forward = forward(decide(&list, &incoming, None));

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
        assert_eq!(remembered.list, "id-vorstand");
        assert_eq!(addresses(&remembered.reply_to), ["max@example.org"]);
    }

    #[test]
    fn ident_is_only_added_to_the_list_itself() {
        let list = MockMailinglist::vorstand();
        let incoming = mail("max@example.org", "vorstand@qed-verein.de");
        let mut forward = forward(decide(&list, &incoming, None));
        forward.to.push(addr("someone@example.org"));
        let forward = forward.add_ident("abc");
        assert_eq!(
            forward.from.address_with_ident(),
            "vorstand+abc@qed-verein.de"
        );
        let to: Vec<_> = forward
            .to
            .iter()
            .map(MailAddress::address_with_ident)
            .collect();
        assert_eq!(to, ["vorstand+abc@qed-verein.de", "someone@example.org"]);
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
            list: "id-vorstand".into(),
            reply_to: vec![addr("max@example.org")],
        };
        let forward = forward(decide(&list, &incoming, Some(&original)));

        assert_eq!(forward.from.address(), "vorstand@qed-verein.de");
        assert_eq!(forward.from.display_name(), Some("QED-Vorstand"));
        assert_eq!(addresses(&forward.to), ["max@example.org"]);
        assert_eq!(
            addresses(&forward.recipients),
            ["max@example.org", "v2@qed-verein.de"]
        );
        assert!(forward.remember.is_none());
    }

    fn webmaster() -> Vec<MailAddress> {
        vec![addr("webmaster@qed-verein.de")]
    }

    /// The Vorstand, but only `senders` may write and the webmaster moderates.
    fn moderated_vorstand(senders: &[&str]) -> MockMailinglist {
        let mut list = MockMailinglist::vorstand();
        list.policy.senders = Access::Only(senders.iter().map(|a| addr(a)).collect());
        list.policy.unaccepted = Unaccepted::Hold {
            moderators: webmaster(),
        };
        list
    }

    fn original() -> StoredOriginal {
        StoredOriginal {
            list: "id-vorstand".into(),
            reply_to: vec![addr("max@example.org")],
        }
    }

    fn held(reason: NotAccepted) -> Action {
        Action::HoldForModeration {
            moderators: webmaster(),
            reason,
        }
    }

    #[test]
    fn reply_by_non_replier_is_held() {
        // may write to the list, but not reply on its behalf
        let list = moderated_vorstand(&["evil@example.org"]);
        let incoming = mail("evil@example.org", "vorstand+abc@qed-verein.de");
        assert_eq!(
            decide(&list, &incoming, Some(&original())),
            held(NotAccepted::UnknownReplier(addr("evil@example.org")))
        );
    }

    #[test]
    fn replies_nobody_may_send_are_held_not_rejected() {
        // replies are supported, but each one needs a moderator
        let mut list = moderated_vorstand(&[]);
        list.policy.repliers = Some(Access::nobody());
        let incoming = mail("v1@qed-verein.de", "vorstand+abc@qed-verein.de");
        assert_eq!(
            decide(&list, &incoming, Some(&original())),
            held(NotAccepted::UnknownReplier(addr("v1@qed-verein.de")))
        );
        // without replies the ident is rejected before any moderation
        list.policy.repliers = None;
        assert_eq!(
            decide(&list, &incoming, Some(&original())),
            Action::Reject(RejectReason::IdentOnListWithoutReplies)
        );
    }

    #[test]
    fn replies_do_not_need_to_be_allowed_senders() {
        let list = moderated_vorstand(&[]);
        let incoming = mail("v1@qed-verein.de", "vorstand+abc@qed-verein.de");
        forward(decide(&list, &incoming, Some(&original())));
    }

    #[test]
    fn unmoderated_lists_reject_instead_of_holding() {
        let list = MockMailinglist::vorstand();
        let incoming = mail("evil@example.org", "vorstand+abc@qed-verein.de");
        assert_eq!(
            decide(&list, &incoming, Some(&original())),
            Action::Reject(RejectReason::NotAccepted(NotAccepted::UnknownReplier(
                addr("evil@example.org")
            )))
        );
    }

    #[test]
    fn forged_replier_is_not_accepted() {
        // the envelope sender of a member does not help without DMARC on From
        let list = MockMailinglist::vorstand();
        for dmarc in [AuthResult::None, AuthResult::Fail, AuthResult::SoftFail] {
            let mut incoming = mail("v1@qed-verein.de", "vorstand+abc@qed-verein.de");
            incoming.checks.dmarc = dmarc;
            assert_eq!(
                decide(&list, &incoming, Some(&original())),
                Action::Reject(RejectReason::NotAccepted(NotAccepted::Unauthenticated {
                    address: addr("v1@qed-verein.de"),
                    dmarc,
                }))
            );
        }
    }

    #[test]
    fn allowed_senders_are_checked_on_the_authenticated_from() {
        let list = moderated_vorstand(&["max@example.org"]);
        // an allowed envelope sender does not make a foreign From allowed
        let mut incoming = mail("max@example.org", "vorstand@qed-verein.de");
        incoming.from = addr("other@example.org");
        assert_eq!(
            decide(&list, &incoming, None),
            held(NotAccepted::UnknownSender(addr("other@example.org")))
        );
        // and an allowed From has to be authenticated
        let mut incoming = mail("max@example.org", "vorstand@qed-verein.de");
        incoming.checks.dmarc = AuthResult::None;
        incoming.checks.spf = AuthResult::Pass;
        assert_eq!(
            decide(&list, &incoming, None),
            held(NotAccepted::Unauthenticated {
                address: addr("max@example.org"),
                dmarc: AuthResult::None
            })
        );
        // whatever the envelope sender is
        let mut incoming = mail("bounces+123@mailer.example.net", "vorstand@qed-verein.de");
        incoming.from = addr("max@example.org");
        incoming.checks.dmarc_domain = Some("example.org".into());
        forward_of(&list, &incoming);
    }

    #[test]
    fn dmarc_pass_for_another_domain_does_not_authenticate() {
        // rspamd checked a different From than we read
        let list = moderated_vorstand(&["v1@qed-verein.de"]);
        let mut incoming = mail("v1@qed-verein.de", "vorstand@qed-verein.de");
        incoming.checks.dmarc_domain = Some("attacker.org".into());
        assert_eq!(
            decide(&list, &incoming, None),
            held(NotAccepted::Unauthenticated {
                address: addr("v1@qed-verein.de"),
                dmarc: AuthResult::None
            })
        );
        let list = MockMailinglist::vorstand();
        let mut incoming = mail("v1@qed-verein.de", "vorstand+abc@qed-verein.de");
        incoming.checks.dmarc_domain = None;
        assert!(matches!(
            decide(&list, &incoming, Some(&original())),
            Action::Reject(RejectReason::NotAccepted(
                NotAccepted::Unauthenticated { .. }
            ))
        ));
    }

    #[test]
    fn lists_open_to_everyone_ignore_authentication() {
        let list = MockMailinglist::vorstand();
        let mut incoming = mail("max@example.org", "vorstand@qed-verein.de");
        incoming.checks.spf = AuthResult::Fail;
        incoming.checks.dmarc = AuthResult::Fail;
        forward_of(&list, &incoming);
    }

    #[test]
    fn reply_with_unknown_or_foreign_ident_is_rejected() {
        let list = MockMailinglist::vorstand();
        let incoming = mail("v1@qed-verein.de", "vorstand+abc@qed-verein.de");
        assert_eq!(
            decide(&list, &incoming, None),
            Action::Reject(RejectReason::UnknownIdent)
        );
        let foreign = StoredOriginal {
            list: "orga@lists.qed-verein.de".into(),
            reply_to: vec![addr("max@example.org")],
        };
        assert_eq!(
            decide(&list, &incoming, Some(&foreign)),
            Action::Reject(RejectReason::IdentOfOtherList)
        );
    }

    #[test]
    fn automatic_replies_are_not_relayed_to_the_original_sender() {
        let list = MockMailinglist::vorstand();
        let original = StoredOriginal {
            list: "vorstand@qed-verein.de".into(),
            reply_to: vec![addr("max@example.org")],
        };
        // out of office of a member of the Vorstand
        let mut incoming = mail("v1@qed-verein.de", "vorstand+abc@qed-verein.de");
        incoming.automatic = true;
        assert_eq!(
            decide(&list, &incoming, Some(&original)),
            Action::Reject(RejectReason::AutomaticReply)
        );
        // from someone else: rejected as well, not held for moderation
        let mut incoming = mail("evil@example.org", "vorstand+abc@qed-verein.de");
        incoming.automatic = true;
        assert_eq!(
            decide(&list, &incoming, Some(&original)),
            Action::Reject(RejectReason::AutomaticReply)
        );
    }

    #[test]
    fn automatic_mails_without_ident_are_forwarded() {
        // e.g. notifications of the bank to the Vorstand
        let list = MockMailinglist::vorstand();
        let mut incoming = mail("bank@example.org", "vorstand@qed-verein.de");
        incoming.automatic = true;
        assert!(forward_of(&list, &incoming).remember.is_some());
    }

    #[test]
    fn detects_automatic_mails() {
        let automatic = |headers: &str| {
            let raw = format!("From: a@b.c\n{headers}\n\nx");
            let message = MessageParser::new().parse(raw.as_bytes()).unwrap();
            is_automatic(&message)
        };
        assert!(!automatic(""));
        assert!(!automatic("Auto-Submitted: no"));
        assert!(!automatic("auto-submitted: No (manually sent)"));
        assert!(!automatic("Precedence: first-class"));
        assert!(automatic("Auto-Submitted: auto-replied"));
        assert!(automatic("Auto-Submitted: auto-generated"));
        assert!(automatic(
            "AUTO-SUBMITTED: Auto-Replied; owner-email=\"a@b.c\""
        ));
        assert!(automatic("X-Autoreply: yes"));
        assert!(automatic("x-autorespond: Vacation"));
        assert!(automatic("X-Autogenerated: Reply"));
        assert!(automatic("Precedence: bulk"));
        assert!(automatic("Precedence: Junk"));
        assert!(automatic("Precedence: list"));
        assert!(!automatic("X-Autoreply: no"));
        assert!(!automatic("X-Autorespond: false"));
        assert!(!automatic("X-Autogenerated: 0"));
    }

    #[test]
    fn ident_on_list_without_replies_is_rejected() {
        let list = MockMailinglist::teilis();
        let incoming = mail(
            "orga@qed-verein.de",
            "wuerzburg27-teilis+abc@lists.qed-verein.de",
        );
        assert_eq!(
            decide(&list, &incoming, None),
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
        let forward = forward(decide(&list, &incoming, None));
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
            decide(&list, &incoming, None),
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
        let forward = forward(decide(&list, &incoming, None));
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
        let forward = forward(decide(&list, &incoming.clone(), None));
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
        forward(decide(list, incoming, None))
    }

    #[test]
    fn mails_already_forwarded_by_the_list_are_rejected() {
        let list = MockMailinglist::vorstand();
        let mut incoming = mail("max@example.org", "vorstand@qed-verein.de");
        incoming.processed_by = vec!["ID-Vorstand.qed-verein.de".into()];
        assert_eq!(
            decide(&list, &incoming, None),
            Action::Reject(RejectReason::Loop)
        );
        // went through another list in between
        incoming.processed_by = vec![
            "id-other.lists.qed-verein.de".into(),
            "id-vorstand.qed-verein.de".into(),
        ];
        assert_eq!(
            decide(&list, &incoming, None),
            Action::Reject(RejectReason::Loop)
        );
    }

    fn spam() -> IncomingMail {
        let mut incoming = mail("max@example.org", "vorstand@qed-verein.de");
        incoming.checks.spam = SpamResult::Spam;
        incoming
    }

    #[test]
    fn spam_is_held_by_moderated_lists() {
        let mut list = moderated_vorstand(&["max@example.org"]);
        list.policy.spam = SpamPolicy::FilterSpam;
        assert_eq!(
            decide(&list, &spam(), None),
            held(NotAccepted::Spam(SpamResult::Spam))
        );
    }

    #[test]
    fn spam_is_rejected_by_unmoderated_lists() {
        let mut list = MockMailinglist::vorstand();
        list.policy.spam = SpamPolicy::FilterSpam;
        assert_eq!(
            decide(&list, &spam(), None),
            Action::Reject(RejectReason::NotAccepted(NotAccepted::Spam(
                SpamResult::Spam
            )))
        );
    }

    #[test]
    fn spam_is_forwarded_if_the_list_ignores_it() {
        forward_of(&MockMailinglist::vorstand(), &spam());
    }

    fn bounce(recipient: &str) -> IncomingMail {
        let mut incoming = mail("mailer-daemon@example.org", recipient);
        incoming.envelope_from = None;
        incoming.automatic = true;
        incoming
    }

    #[test]
    fn bounces_are_forwarded_by_lists_open_to_everyone_with_empty_sender() {
        let list = MockMailinglist::vorstand();
        let forward = forward_of(&list, &bounce("vorstand@qed-verein.de"));
        assert!(forward.null_sender);
        assert!(!forward_of(&list, &mail("max@example.org", "vorstand@qed-verein.de")).null_sender);
    }

    #[test]
    fn bounces_are_held_by_moderated_lists() {
        let list = moderated_vorstand(&["max@example.org"]);
        assert_eq!(
            decide(&list, &bounce("vorstand@qed-verein.de"), None),
            held(NotAccepted::UnknownSender(addr(
                "mailer-daemon@example.org"
            )))
        );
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
            IncomingMail::parse(&message, None).unwrap().checks,
            CheckResults {
                spf: AuthResult::Pass,
                dmarc: AuthResult::Fail,
                dmarc_domain: None,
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
            decide(&list, &incoming, None),
            Action::Reject(RejectReason::AddressTooLong)
        );
        assert!(check_list(&list).is_err());
    }

    #[test]
    fn check_list_only_cares_about_the_length_if_there_are_replies() {
        let mut list = MockMailinglist::vorstand();
        assert_eq!(check_list(&list), Ok(()));
        // 51 + "+" + 12 = 64 characters fit
        list.from_address = MailAddress::new(&format!("{}@qed-verein.de", "x".repeat(51))).unwrap();
        assert_eq!(check_list(&list), Ok(()));
        list.from_address = MailAddress::new(&format!("{}@qed-verein.de", "x".repeat(52))).unwrap();
        assert!(check_list(&list).is_err());
        list.policy.repliers = None;
        assert_eq!(check_list(&list), Ok(()));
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
        let mail = IncomingMail::parse(&message, None).unwrap();
        assert_eq!(mail.envelope_from.unwrap().address(), "root@postfix.test");
        assert_eq!(mail.recipient.address(), "foo@qed-verein.de");
        assert_eq!(mail.recipient.ident(), Some("bar"));
        assert_eq!(mail.from.display_name(), Some("Me"));
        assert_eq!(mail.from.address(), "me@localhost");
        assert_eq!(
            addresses(&mail.reply_to),
            ["a@example.org", "b@example.org"]
        );
        assert_eq!(mail.processed_by, ["Foo@qed-verein.de"]);
    }

    #[test]
    fn parses_the_empty_sender_of_bounces() {
        let message = MessageParser::new()
            .parse(b"Return-Path: <>\nDelivered-To: l@b.c\nFrom: MAILER-DAEMON@b.c\n\nx")
            .unwrap();
        assert_eq!(
            IncomingMail::parse(&message, None).unwrap().envelope_from,
            None
        );
    }

    #[test]
    fn parse_reports_missing_headers() {
        let parse = |raw: &[u8]| {
            let message = MessageParser::new().parse(raw).unwrap();
            IncomingMail::parse(&message, None)
        };
        assert_eq!(
            parse(b"Return-Path: <a@b.c>\nDelivered-To: l@b.c\n\nx"),
            Err(ProcessingError::MissingFrom)
        );
        assert_eq!(
            parse(b"Return-Path: <a@b.c>\nDelivered-To: l@b.c\nFrom: a@b.c, d@e.f\n\nx"),
            Err(ProcessingError::MultipleFrom)
        );
        // rspamd and we might read different ones
        assert_eq!(
            parse(b"Return-Path: <a@b.c>\nDelivered-To: l@b.c\nFrom: a@b.c\nFrom: d@e.f\n\nx"),
            Err(ProcessingError::MultipleFrom)
        );
        assert_eq!(
            parse(b"Delivered-To: l@b.c\nFrom: a@b.c\n\nx"),
            Err(ProcessingError::MissingEnvelopeFrom)
        );
        assert_eq!(
            parse(b"Return-Path: <nonsense>\nDelivered-To: l@b.c\nFrom: a@b.c\n\nx"),
            Err(ProcessingError::MissingEnvelopeFrom)
        );
        assert_eq!(
            parse(b"Return-Path: <a@b.c>\nFrom: a@b.c\n\nx"),
            Err(ProcessingError::MissingRecipient)
        );
    }
}

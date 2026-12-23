//! Executes actions that were determined by the logic.
use crate::idents::{IdentStore, IdentStoreError};
use crate::incoming;
use crate::interface::{InvalidAddress, MailAddress, Mailinglist};
use crate::logic::{Action, Forward, IncomingMail, NotAccepted, decide};
use crate::notify::{Notification, Notifier, notify_or_log};
use crate::scanner::{self, MailFolder};
use crate::sender::{SendError, Sender};
use std::fmt::Display;
use std::path::Path;
use tracing::{error, warn};

/// Result of mail handling
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Forwarded and moved to `cur`.
    Forwarded,
    /// Waiting for moderation in `hold`.
    Held,
    /// Not forwardable, moved to `rejected`.
    Rejected,
    /// Could not be handled because of a permanent error, moved to `failed`.
    Failed,
}

/// Errors while handling a mail. See [`HandleError::is_permanent`] and
/// [`handle_mail`] for which ones are tried again.
#[derive(Debug, thiserror::Error)]
pub enum HandleError {
    #[error(transparent)]
    Address(#[from] InvalidAddress),
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Store(#[from] IdentStoreError),
    #[error(transparent)]
    Send(#[from] SendError),
}

impl HandleError {
    /// Whether trying again cannot help.
    pub fn is_permanent(&self) -> bool {
        match self {
            HandleError::Address(_) => true,
            HandleError::Io(_) => false,
            HandleError::Store(e) => e.is_permanent(),
            HandleError::Send(e) => e.is_permanent(),
        }
    }
}

/// Moves the mail to `failed` and notifies about it.
pub async fn give_up(
    path: &Path,
    reason: &dyn Display,
    owner: &MailAddress,
    notifier: &impl Notifier,
) -> std::io::Result<Outcome> {
    error!("Giving up on {path:?}: {reason}");
    let control_mail = is_control_mail(path, owner).await;
    let target = scanner::move_to(path, MailFolder::Failed).await?;
    // Our own notification failing again would create the next one.
    if !control_mail {
        notify_or_log(
            notifier,
            Notification::GaveUp {
                mail: target,
                reason: reason.to_string(),
            },
        )
        .await;
    }
    Ok(Outcome::Failed)
}

/// See [`incoming::is_control_mail`]. A mail that cannot be read is not one.
async fn is_control_mail(path: &Path, owner: &MailAddress) -> bool {
    tokio::fs::read(path)
        .await
        .is_ok_and(|raw| incoming::is_control_mail(&raw, owner))
}

/// Handles one mail that was delivered to the mailbox of `list`.
///
/// Only temporary errors are returned, permanent ones move the mail to
/// `failed`, since trying again cannot help. If that move fails, its IO error
/// is returned, which is temporary: the mail stays in `new` and is moved on a
/// later try instead of being lost.
/// `authserv_id` is the id our server writes into `Authentication-Results`,
/// see [`incoming::parse`].
pub async fn handle_mail(
    list: &impl Mailinglist,
    store: &IdentStore,
    sender: &Sender,
    notifier: &impl Notifier,
    authserv_id: Option<&str>,
    path: &Path,
) -> Result<Outcome, HandleError> {
    match process_mail(list, store, sender, notifier, authserv_id, path).await {
        Err(e) if e.is_permanent() => Ok(give_up(path, &e, sender.owner(), notifier).await?),
        result => result,
    }
}

async fn handle_forward(
    mut forward: Forward,
    list: &impl Mailinglist,
    store: &IdentStore,
    sender: &Sender,
    notifier: &impl Notifier,
    path: &Path,
    raw: Vec<u8>,
) -> Result<Outcome, HandleError> {
    let ident = match &forward.remember {
        Some(original) => Some(store.store(original).await?),
        None => None,
    };
    if let Some(ident) = &ident {
        forward = forward.add_ident(ident);
    }
    let sent = sender.forward(list, &raw, &forward).await;
    // Nobody got the ident, and a retry stores the original again.
    if sent.is_err()
        && let Some(ident) = &ident
        && let Err(e) = store.remove(ident).await
    {
        error!("Could not remove unused ident {ident}: {e}");
    }
    let skipped = match sent {
        Ok(skipped) => skipped,
        // Trying again does not help, and there is nobody to miss it.
        Err(SendError::NoRecipients) => {
            warn!("Nobody to forward {path:?} to");
            vec![]
        }
        Err(e) => return Err(e.into()),
    };
    let target = scanner::move_to(path, MailFolder::Cur).await?;
    if !skipped.is_empty() {
        let notification = Notification::SkippedRecipients {
            mail: target,
            recipients: skipped,
        };
        notify_or_log(notifier, notification).await;
    }
    Ok(Outcome::Forwarded)
}

async fn handle_moderation(
    moderators: Vec<MailAddress>,
    reason: NotAccepted,
    sender: &Sender,
    path: &Path,
    incoming: IncomingMail,
) -> Result<Outcome, HandleError> {
    // todo: send control mails to the moderators
    // This is only a dummy impl for testing purposes
    let notified = sender
                .send_text_mail(
                    MailAddress::with_name("Control", "control@lists.qed-verein.de")?,
                    &moderators,
                    "Mail held for moderation",
                    &format!(
                        "There is a mail held for moderation:\nEnvelope From:{}\nFrom: {}\nTo: {}\nReason{reason}",
                        crate::logic::envelope_display(&incoming.envelope_from), incoming.from, incoming.recipient
                    ),
                )
                .await;
    match notified {
        Ok(()) => {}
        // Trying again does not help, and the mail is safe in `hold`.
        Err(SendError::NoRecipients) => {
            warn!("No moderators to notify about {path:?}")
        }
        Err(e) => return Err(e.into()),
    }
    warn!("Holding {path:?} for moderation by {moderators:?}");
    scanner::move_to(path, MailFolder::Hold).await?;
    Ok(Outcome::Held)
}

async fn process_mail(
    list: &impl Mailinglist,
    store: &IdentStore,
    sender: &Sender,
    notifier: &impl Notifier,
    authserv_id: Option<&str>,
    path: &Path,
) -> Result<Outcome, HandleError> {
    let raw = tokio::fs::read(path).await?;
    let incoming = match incoming::parse(&raw, authserv_id, sender.owner()) {
        Ok(incoming) => incoming,
        Err(e) => {
            warn!("Rejecting {path:?}: {e}");
            scanner::move_to(path, MailFolder::Rejected).await?;
            return Ok(Outcome::Rejected);
        }
    };

    let original = match incoming.recipient.ident() {
        Some(ident) => store.get(ident).await?,
        None => None,
    };

    match decide(list, &incoming, original.as_ref()) {
        Action::Forward(forward) => {
            handle_forward(forward, list, store, sender, notifier, path, raw).await
        }
        Action::HoldForModeration { moderators, reason } => {
            handle_moderation(moderators, reason, sender, path, incoming).await
        }
        Action::Reject(reason) => {
            // todo: send an info mail to the webmaster
            warn!("Rejecting {path:?}: {reason}");
            scanner::move_to(path, MailFolder::Rejected).await?;
            Ok(Outcome::Rejected)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::headers::CONTROL_HEADER;
    use crate::interface::MailAddress;
    use crate::interface::Unaccepted;
    use crate::interface::mock::MockMailinglist;
    use crate::notify::RecordingNotifier;
    use mail_parser::MessageParser;
    use std::path::PathBuf;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::TcpListener;
    use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

    #[test]
    fn invalid_stored_addresses_are_permanent() {
        let invalid = HandleError::from(IdentStoreError::InvalidAddress("a b".into()));
        assert!(invalid.is_permanent());
        let down = HandleError::from(IdentStoreError::Sqlx(sqlx::Error::PoolTimedOut));
        assert!(!down.is_permanent());
    }

    #[derive(Debug)]
    struct Sent {
        from: String,
        to: Vec<String>,
        data: String,
    }

    /// Minimal smtp server that records everything it receives.
    async fn fake_smtp() -> (u16, UnboundedReceiver<Sent>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (sent_tx, sent_rx) = unbounded_channel();
        tokio::spawn(async move {
            loop {
                let (stream, _) = listener.accept().await.unwrap();
                let sent_tx = sent_tx.clone();
                tokio::spawn(async move {
                    let (reader, mut writer) = stream.into_split();
                    let mut reader = BufReader::new(reader);
                    writer.write_all(b"220 fake\r\n").await.unwrap();
                    let (mut from, mut to) = (String::new(), vec![]);
                    let mut line = String::new();
                    loop {
                        line.clear();
                        if reader.read_line(&mut line).await.unwrap() == 0 {
                            return;
                        }
                        let upper = line.to_ascii_uppercase();
                        let address = || line.split(['<', '>']).nth(1).unwrap().to_string();
                        let reply = if upper.starts_with("EHLO") {
                            "250 fake\r\n"
                        } else if upper.starts_with("MAIL FROM") {
                            from = address();
                            "250 ok\r\n"
                        } else if upper.starts_with("RCPT TO") {
                            // refuses recipients like a relay without that user
                            if address().starts_with("unknown") {
                                "550 no such user\r\n"
                            } else {
                                to.push(address());
                                "250 ok\r\n"
                            }
                        } else if upper.starts_with("DATA") {
                            writer.write_all(b"354 go\r\n").await.unwrap();
                            let mut data = String::new();
                            loop {
                                line.clear();
                                reader.read_line(&mut line).await.unwrap();
                                if line == ".\r\n" {
                                    break;
                                }
                                data.push_str(&line);
                            }
                            let _ = sent_tx.send(Sent {
                                from: from.clone(),
                                to: std::mem::take(&mut to),
                                data,
                            });
                            "250 queued\r\n"
                        } else if upper.starts_with("QUIT") {
                            writer.write_all(b"221 bye\r\n").await.unwrap();
                            return;
                        } else {
                            "250 ok\r\n"
                        };
                        writer.write_all(reply.as_bytes()).await.unwrap();
                    }
                });
            }
        });
        (port, sent_rx)
    }

    struct Setup {
        mailbox: PathBuf,
        store: IdentStore,
        sender: Sender,
        sent: UnboundedReceiver<Sent>,
        notifier: RecordingNotifier,
    }

    async fn setup(name: &str) -> Setup {
        let mailbox =
            std::env::temp_dir().join(format!("qedlists2-handler-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&mailbox);
        std::fs::create_dir_all(mailbox.join(MailFolder::New)).unwrap();
        let store = IdentStore::open(mailbox.join("idents.sqlite"))
            .await
            .unwrap();
        let (port, sent) = fake_smtp().await;
        let owner = MailAddress::new("webmaster@qed-verein.de").unwrap();
        let sender = Sender::new(owner, &format!("smtp://127.0.0.1:{port}")).unwrap();
        Setup {
            mailbox,
            store,
            sender,
            sent,
            notifier: RecordingNotifier::default(),
        }
    }

    fn deliver(
        mailbox: &Path,
        name: &str,
        envelope_from: &str,
        recipient: &str,
        from: &str,
    ) -> PathBuf {
        let path = mailbox.join(MailFolder::New).join(name);
        let domain = from.rsplit('@').next().unwrap().trim_end_matches('>');
        let mail = format!(
            "Return-Path: <{envelope_from}>\nDelivered-To: {recipient}\nAuthentication-Results: mx; dmarc=pass header.from={domain}\nFrom: {from}\nTo: {recipient}\nSubject: Hallo\n\nText\n"
        );
        std::fs::write(&path, mail).unwrap();
        path
    }

    #[tokio::test]
    async fn request_and_reply() {
        let mut s = setup("request-reply").await;
        let list = MockMailinglist::vorstand();

        let path = deliver(
            &s.mailbox,
            "1",
            "max@example.org",
            "vorstand@qed-verein.de",
            "Max <max@example.org>",
        );
        let outcome = handle_mail(&list, &s.store, &s.sender, &s.notifier, None, &path)
            .await
            .unwrap();
        assert_eq!(outcome, Outcome::Forwarded);
        assert!(s.mailbox.join(MailFolder::Cur).join("1:2,").exists() && !path.exists());

        let request = s.sent.recv().await.unwrap();
        assert_eq!(request.from, "webmaster@qed-verein.de");
        assert_eq!(request.to, ["v1@qed-verein.de", "v2@qed-verein.de"]);
        let parsed = MessageParser::new().parse(request.data.as_bytes()).unwrap();
        let from = parsed.headers().from().unwrap().first().unwrap();
        let from_line = from.address().unwrap().to_string();
        let ident = from_line
            .strip_prefix("vorstand+")
            .and_then(|rest| rest.split('@').next())
            .unwrap()
            .to_string();
        assert_eq!(ident.len(), 12, "{from_line}");
        assert!(request.data.ends_with("\r\nText\r\n"));
        // receivers are only in the envelope, never in the headers. `To`
        // has the ident as well, so "reply all" only goes to the ident.
        let to = format!("To: vorstand+{ident}@qed-verein.de\r\n");
        assert!(request.data.contains(&to), "{}", request.data);
        assert!(!request.data.contains("v1@") && !request.data.contains("v2@"));

        let recipient = format!("vorstand+{ident}@qed-verein.de");
        let path = deliver(
            &s.mailbox,
            "2",
            "v2@qed-verein.de",
            &recipient,
            "V2 <v2@qed-verein.de>",
        );
        let outcome = handle_mail(&list, &s.store, &s.sender, &s.notifier, None, &path)
            .await
            .unwrap();
        assert_eq!(outcome, Outcome::Forwarded);
        let reply = s.sent.recv().await.unwrap();
        assert_eq!(reply.to, ["max@example.org", "v1@qed-verein.de"]);
        assert!(
            reply.data.contains("To: Max <max@example.org>\r\n"),
            "{}",
            reply.data
        );
        assert!(!reply.data.contains("v1@"), "{}", reply.data);
        assert!(request.data.contains("List-Id: "), "{}", request.data);
        assert!(!reply.data.contains("List-"), "{}", reply.data);
        assert!(!reply.data.contains("Precedence"), "{}", reply.data);
        assert!(
            reply
                .data
                .contains("From: QED-Vorstand <vorstand@qed-verein.de>\r\n"),
            "{}",
            reply.data
        );
    }

    #[tokio::test]
    async fn moves_held_and_rejected_mails() {
        let mut s = setup("held-rejected").await;
        let list = MockMailinglist::teilis();

        let path = deliver(
            &s.mailbox,
            "held",
            "teili@qed-verein.de",
            "wuerzburg27-teilis@lists.qed-verein.de",
            "t <teili@qed-verein.de>",
        );
        assert_eq!(
            handle_mail(&list, &s.store, &s.sender, &s.notifier, None, &path)
                .await
                .unwrap(),
            Outcome::Held
        );
        assert!(s.mailbox.join(MailFolder::Hold).join("held").exists());
        let notice = s.sent.recv().await.unwrap();
        assert!(
            notice.data.contains("X-Russell-Control: yes\r\n"),
            "{}",
            notice.data
        );
        assert!(notice.data.contains("Auto-Submitted: auto-generated\r\n"));

        let path = deliver(
            &s.mailbox,
            "ident",
            "orga@qed-verein.de",
            "wuerzburg27-teilis+abc@lists.qed-verein.de",
            "o <orga@qed-verein.de>",
        );
        assert_eq!(
            handle_mail(&list, &s.store, &s.sender, &s.notifier, None, &path)
                .await
                .unwrap(),
            Outcome::Rejected
        );
        assert!(s.mailbox.join(MailFolder::Rejected).join("ident").exists());

        let path = s.mailbox.join(MailFolder::New).join("garbage");
        std::fs::write(&path, "no headers at all").unwrap();
        assert_eq!(
            handle_mail(&list, &s.store, &s.sender, &s.notifier, None, &path)
                .await
                .unwrap(),
            Outcome::Rejected
        );
        assert!(
            s.mailbox
                .join(MailFolder::Rejected)
                .join("garbage")
                .exists()
        );
    }

    #[tokio::test]
    async fn bounces_are_forwarded_with_the_empty_sender() {
        let mut s = setup("bounce").await;
        // unmoderated, like the owner list
        let list = MockMailinglist::vorstand();
        let path = deliver(
            &s.mailbox,
            "bounce",
            "",
            "vorstand@qed-verein.de",
            "Mail Delivery System <MAILER-DAEMON@example.org>",
        );
        assert_eq!(
            handle_mail(&list, &s.store, &s.sender, &s.notifier, None, &path)
                .await
                .unwrap(),
            Outcome::Forwarded
        );
        let sent = s.sent.recv().await.unwrap();
        assert_eq!(sent.from, "");
        assert_eq!(sent.to, ["v1@qed-verein.de", "v2@qed-verein.de"]);
    }

    fn list_with_receivers(receivers: &[&str]) -> MockMailinglist {
        let mut list = MockMailinglist::austausch();
        list.receivers = receivers
            .iter()
            .map(|a| MailAddress::new(a).unwrap())
            .collect();
        list
    }

    fn deliver_to_austausch(mailbox: &Path, name: &str) -> PathBuf {
        deliver(
            mailbox,
            name,
            "t1@qed-verein.de",
            "wuerzburg27-austausch@lists.qed-verein.de",
            "t <t1@qed-verein.de>",
        )
    }

    #[tokio::test]
    async fn refused_or_invalid_recipients_do_not_block_the_others() {
        let mut s = setup("partial").await;
        let list = list_with_receivers(&[
            "t1@qed-verein.de",
            "unknown@qed-verein.de",
            "not..valid@qed-verein.de",
            "t2@qed-verein.de",
        ]);
        let path = deliver_to_austausch(&s.mailbox, "1");
        assert_eq!(
            handle_mail(&list, &s.store, &s.sender, &s.notifier, None, &path)
                .await
                .unwrap(),
            Outcome::Forwarded
        );
        let sent = s.sent.recv().await.unwrap();
        assert_eq!(sent.to, ["t1@qed-verein.de", "t2@qed-verein.de"]);
        assert_eq!(
            s.notifier.sent(),
            [Notification::SkippedRecipients {
                mail: s.mailbox.join(MailFolder::Cur).join("1:2,"),
                recipients: vec![MailAddress::new("not..valid@qed-verein.de").unwrap()],
            }]
        );
    }

    #[tokio::test]
    async fn mails_nobody_accepts_are_moved_to_failed() {
        let s = setup("all-refused").await;
        let list = list_with_receivers(&["unknown@qed-verein.de", "unknown2@qed-verein.de"]);
        let path = deliver_to_austausch(&s.mailbox, "1");
        assert_eq!(
            handle_mail(&list, &s.store, &s.sender, &s.notifier, None, &path)
                .await
                .unwrap(),
            Outcome::Failed
        );
        let failed = s.mailbox.join(MailFolder::Failed).join("1");
        assert!(failed.exists());
        assert!(!path.exists());
        assert!(matches!(
            s.notifier.sent().as_slice(),
            [Notification::GaveUp { mail, .. }] if *mail == failed
        ));
    }

    #[tokio::test]
    async fn failing_control_mails_are_not_notified_about() {
        let s = setup("control").await;
        let list = list_with_receivers(&["unknown@qed-verein.de"]);
        let write = |name: &str, envelope_from: &str| {
            let path = s.mailbox.join(MailFolder::New).join(name);
            std::fs::write(
                &path,
                format!(
                    "Return-Path: <{envelope_from}>\nDelivered-To: wuerzburg27-austausch@lists.qed-verein.de\n\
Authentication-Results: mx; dmarc=pass header.from=qed-verein.de\nFrom: t1@qed-verein.de\n{CONTROL_HEADER}: yes\n\nText\n"
                ),
            )
            .unwrap();
            path
        };
        let path = write("ours", "WEBMASTER@qed-verein.de");
        assert_eq!(
            handle_mail(&list, &s.store, &s.sender, &s.notifier, None, &path)
                .await
                .unwrap(),
            Outcome::Failed
        );
        assert!(s.notifier.sent().is_empty());

        // Anyone can add the header, it only counts on mails from the owner.
        let path = write("forged", "t1@qed-verein.de");
        assert_eq!(
            handle_mail(&list, &s.store, &s.sender, &s.notifier, None, &path)
                .await
                .unwrap(),
            Outcome::Failed
        );
        assert_eq!(s.notifier.sent().len(), 1);
    }

    #[tokio::test]
    async fn forwards_keep_the_control_header_only_for_our_own_mails() {
        let mut s = setup("control-forward").await;
        let list = MockMailinglist::vorstand();
        let write = |name: &str, envelope_from: &str| {
            let path = s.mailbox.join(MailFolder::New).join(name);
            std::fs::write(
                &path,
                format!(
                    "Return-Path: <{envelope_from}>\nDelivered-To: vorstand@qed-verein.de\n\
From: someone@example.org\n{CONTROL_HEADER}: yes\n\nText\n"
                ),
            )
            .unwrap();
            path
        };
        let marked = |data: &str| data.contains(&format!("{CONTROL_HEADER}: yes\r\n"));

        // Otherwise it would count as ours once the forward, sent by the
        // owner, failed on another of our lists.
        let path = write("forged", "someone@example.org");
        handle_mail(&list, &s.store, &s.sender, &s.notifier, None, &path)
            .await
            .unwrap();
        let forwarded = s.sent.recv().await.unwrap();
        assert!(!marked(&forwarded.data), "{}", forwarded.data);

        // A failure of the forward must not cause the next notification.
        let path = write("ours", "webmaster@qed-verein.de");
        handle_mail(&list, &s.store, &s.sender, &s.notifier, None, &path)
            .await
            .unwrap();
        let forwarded = s.sent.recv().await.unwrap();
        assert!(marked(&forwarded.data), "{}", forwarded.data);
        assert_eq!(forwarded.data.matches(CONTROL_HEADER).count(), 1);
    }

    #[tokio::test]
    async fn lists_without_receivers_or_moderators_do_not_retry() {
        let mut s = setup("nobody").await;
        let list = list_with_receivers(&[]);
        let path = deliver_to_austausch(&s.mailbox, "forward");
        assert_eq!(
            handle_mail(&list, &s.store, &s.sender, &s.notifier, None, &path)
                .await
                .unwrap(),
            Outcome::Forwarded
        );
        assert!(s.mailbox.join(MailFolder::Cur).join("forward:2,").exists());

        let mut list = MockMailinglist::teilis();
        list.policy.unaccepted = Unaccepted::Hold { moderators: vec![] };
        let path = deliver(
            &s.mailbox,
            "held",
            "teili@qed-verein.de",
            "wuerzburg27-teilis@lists.qed-verein.de",
            "t <teili@qed-verein.de>",
        );
        assert_eq!(
            handle_mail(&list, &s.store, &s.sender, &s.notifier, None, &path)
                .await
                .unwrap(),
            Outcome::Held
        );
        assert!(s.mailbox.join(MailFolder::Hold).join("held").exists());
        assert!(s.sent.try_recv().is_err());
    }

    #[tokio::test]
    async fn failing_smtp_keeps_the_mail_in_new() {
        let s = setup("smtp-down").await;
        let owner = MailAddress::new("webmaster@qed-verein.de").unwrap();
        // nothing listens on port 1
        let sender = Sender::new(owner, "smtp://127.0.0.1:1").unwrap();
        let list = MockMailinglist::vorstand();
        let path = deliver(
            &s.mailbox,
            "1",
            "max@example.org",
            "vorstand@qed-verein.de",
            "Max <max@example.org>",
        );
        let error = handle_mail(&list, &s.store, &sender, &s.notifier, None, &path)
            .await
            .unwrap_err();
        assert!(!error.is_permanent(), "{error}");
        assert!(path.exists());
        // the retry stores it again
        assert_eq!(s.store.count().await, 0);
    }

    #[tokio::test]
    async fn originals_of_mails_that_were_not_sent_are_not_kept() {
        let s = setup("unsent-original").await;
        let mut list = MockMailinglist::vorstand();
        list.receivers = vec![MailAddress::new("unknown@qed-verein.de").unwrap()];
        let path = deliver(
            &s.mailbox,
            "1",
            "max@example.org",
            "vorstand@qed-verein.de",
            "Max <max@example.org>",
        );
        assert_eq!(
            handle_mail(&list, &s.store, &s.sender, &s.notifier, None, &path)
                .await
                .unwrap(),
            Outcome::Failed
        );
        assert_eq!(s.store.count().await, 0);
    }
}

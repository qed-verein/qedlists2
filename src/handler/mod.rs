use crate::idents::{IdentStore, IdentStoreError};
use crate::interface::{InvalidAddress, MailAddress, Mailinglist};
use crate::logic::{Action, Forwarder, IncomingMail};
use crate::scanner::{self, MailFolder};
#[cfg(test)]
use crate::sender::TransportConfig;
use crate::sender::{SendError, Sender};
use mail_parser::MessageParser;
use std::path::Path;
use tracing::warn;

/// Result of mail handling
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Forwarded and moved to `cur`.
    Forwarded,
    /// Waiting for moderation in `hold`.
    Held,
    /// Not forwardable, moved to `rejected`.
    Rejected,
}

/// Errors that leave the mail in `new`, so it is tried again later.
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

/// Handles one mail that was delivered to the mailbox of `list`.
pub async fn handle_mail(
    list: &impl Mailinglist,
    store: &IdentStore,
    sender: &Sender,
    path: &Path,
) -> Result<Outcome, HandleError> {
    let raw = tokio::fs::read(path).await?;
    let Some(message) = MessageParser::new().parse(&raw) else {
        warn!("Rejecting {path:?}: could not be parsed");
        scanner::move_to(path, MailFolder::Rejected).await?;
        return Ok(Outcome::Rejected);
    };
    let incoming = match IncomingMail::parse(&message) {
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

    match Forwarder::process(list, &incoming, original.as_ref()) {
        Action::Forward(forward) => {
            sender.forward(list, &raw, forward).await?;
            scanner::move_to(path, MailFolder::Cur).await?;
            Ok(Outcome::Forwarded)
        }
        Action::HoldForModeration { moderators, reason } => {
            // todo: send control mails to the moderators
            // This is only a dummy impl for testing purposes
            sender
                .send_text_mail(
                    MailAddress::with_name("Control", "control@lists.qed-verein.de")?,
                    &moderators,
                    "Mail held for moderation",
                    &format!(
                        "There is a mail held for moderation:\nEnvelope From:{}\nFrom: {}\nTo: {}\nReason{reason}",
                        crate::logic::envelope_display(&incoming.envelope_from), incoming.from, incoming.recipient
                    ),
                )
                .await?;
            warn!("Holding {path:?} for moderation by {moderators:?}");
            scanner::move_to(path, MailFolder::Hold).await?;
            Ok(Outcome::Held)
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
    use crate::interface::MailAddress;
    use crate::interface::mock::MockMailinglist;
    use std::path::PathBuf;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::TcpListener;
    use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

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
                            to.push(address());
                            "250 ok\r\n"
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
        let transport = TransportConfig::Smtp(format!("smtp://127.0.0.1:{port}"));
        let sender = Sender::new(owner, store.clone(), transport).unwrap();
        Setup {
            mailbox,
            store,
            sender,
            sent,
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
        let mail = format!(
            "Return-Path: <{envelope_from}>\nDelivered-To: {recipient}\nAuthentication-Results: mx; dmarc=pass\nFrom: {from}\nTo: {recipient}\nSubject: Hallo\n\nText\n"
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
        let outcome = handle_mail(&list, &s.store, &s.sender, &path)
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
        // receivers are only in the envelope, never in the headers
        assert!(request.data.contains("To: vorstand@qed-verein.de\r\n"));
        assert!(!request.data.contains("v1@") && !request.data.contains("v2@"));

        let recipient = format!("vorstand+{ident}@qed-verein.de");
        let path = deliver(
            &s.mailbox,
            "2",
            "v2@qed-verein.de",
            &recipient,
            "V2 <v2@qed-verein.de>",
        );
        let outcome = handle_mail(&list, &s.store, &s.sender, &path)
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
        let s = setup("held-rejected").await;
        let list = MockMailinglist::teilis();

        let path = deliver(
            &s.mailbox,
            "held",
            "teili@qed-verein.de",
            "wuerzburg27-teilis@lists.qed-verein.de",
            "t <teili@qed-verein.de>",
        );
        assert_eq!(
            handle_mail(&list, &s.store, &s.sender, &path)
                .await
                .unwrap(),
            Outcome::Held
        );
        assert!(s.mailbox.join(MailFolder::Hold).join("held").exists());

        let path = deliver(
            &s.mailbox,
            "ident",
            "orga@qed-verein.de",
            "wuerzburg27-teilis+abc@lists.qed-verein.de",
            "o <orga@qed-verein.de>",
        );
        assert_eq!(
            handle_mail(&list, &s.store, &s.sender, &path)
                .await
                .unwrap(),
            Outcome::Rejected
        );
        assert!(s.mailbox.join(MailFolder::Rejected).join("ident").exists());

        let path = s.mailbox.join(MailFolder::New).join("garbage");
        std::fs::write(&path, "no headers at all").unwrap();
        assert_eq!(
            handle_mail(&list, &s.store, &s.sender, &path)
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
            handle_mail(&list, &s.store, &s.sender, &path)
                .await
                .unwrap(),
            Outcome::Forwarded
        );
        let sent = s.sent.recv().await.unwrap();
        assert_eq!(sent.from, "");
        assert_eq!(sent.to, ["v1@qed-verein.de", "v2@qed-verein.de"]);
    }

    #[tokio::test]
    async fn failing_smtp_keeps_the_mail_in_new() {
        let s = setup("smtp-down").await;
        let owner = MailAddress::new("webmaster@qed-verein.de").unwrap();
        // nothing listens on port 1
        let transport = TransportConfig::Smtp("smtp://127.0.0.1:1".to_string());
        let sender = Sender::new(owner, s.store.clone(), transport).unwrap();
        let list = MockMailinglist::teilis();
        let path = deliver(
            &s.mailbox,
            "1",
            "orga@qed-verein.de",
            "wuerzburg27-teilis@lists.qed-verein.de",
            "o <orga@qed-verein.de>",
        );
        assert!(handle_mail(&list, &s.store, &sender, &path).await.is_err());
        assert!(path.exists());
    }
}

mod rewrite;

use crate::idents::{IdentStore, IdentStoreError};
use crate::interface::{MailAddress, Mailinglist};
use crate::logic::Forward;
use crate::sender::rewrite::to_mailbox;
use lettre::address::{Address, Envelope};
use lettre::message::header::{ContentType, HeaderName, HeaderValue};
use lettre::transport::sendmail::Error as SendmailError;
use lettre::transport::smtp::Error as SmtpError;
use lettre::{AsyncSendmailTransport, AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};
use rewrite::{ListInfo, RewriteError, rewrite, to_address};
use tracing::warn;

/// Marks the mails we write ourselves (moderation notices, notifications).
/// Avoids loops when they have problems.
pub const CONTROL_HEADER: &str = "X-Qedlists-Control";

#[derive(Debug, thiserror::Error)]
pub enum SendError {
    #[error(transparent)]
    Store(#[from] IdentStoreError),
    #[error(transparent)]
    Rewrite(#[from] RewriteError),
    #[error("Invalid envelope: {0}")]
    Envelope(#[from] lettre::error::Error),
    #[error("No recipients")]
    NoRecipients,
    #[error("SMTP error: {0}")]
    Smtp(#[from] SmtpError),
    #[error("Sendmail error: {0}")]
    Sendmail(#[from] SendmailError),
}

impl SendError {
    /// Should we give up on this?
    pub fn is_permanent(&self) -> bool {
        match self {
            SendError::Rewrite(_) | SendError::Envelope(_) | SendError::NoRecipients => true,
            SendError::Smtp(e) => e.is_permanent(),
            // Sendmail doesn't allow us to differentiate here
            SendError::Store(_) | SendError::Sendmail(_) => false,
        }
    }
}

#[derive(Debug, Clone)]
pub enum TransportConfig {
    Sendmail,
    Smtp(String),
}

enum Transport {
    Sendmail(AsyncSendmailTransport<Tokio1Executor>),
    Smtp(AsyncSmtpTransport<Tokio1Executor>),
}

impl Transport {
    async fn send(&self, message: lettre::Message) -> Result<(), SendError> {
        match self {
            Transport::Sendmail(trp) => trp.send(message).await.map_err(SendError::Sendmail),
            Transport::Smtp(trp) => trp.send(message).await.map_err(SendError::Smtp).map(|_| ()),
        }
    }
    async fn send_raw(&self, envelope: &Envelope, email: &[u8]) -> Result<(), SendError> {
        match self {
            Transport::Sendmail(trp) => trp
                .send_raw(envelope, email)
                .await
                .map_err(SendError::Sendmail),
            Transport::Smtp(trp) => trp
                .send_raw(envelope, email)
                .await
                .map_err(SendError::Smtp)
                .map(|_| ()),
        }
    }
}

/// Sends forwarded mails via smtp. Stores the originals we want to be able to
/// reply to.
pub struct Sender {
    transport: Transport,
    store: IdentStore,
    /// Used as envelope sender and in the `List-*` headers.
    owner: MailAddress,
}

impl Sender {
    pub fn new(
        owner: MailAddress,
        store: IdentStore,
        transport_config: TransportConfig,
    ) -> Result<Self, SmtpError> {
        let transport = match transport_config {
            TransportConfig::Sendmail => Transport::Sendmail(AsyncSendmailTransport::new()),
            TransportConfig::Smtp(url) => Transport::Smtp(
                AsyncSmtpTransport::<Tokio1Executor>::from_url(&url)?
                    .allow_partial_recipients(true)
                    .build(),
            ),
        };
        Ok(Self {
            transport,
            store,
            owner,
        })
    }

    pub fn owner(&self) -> &MailAddress {
        &self.owner
    }

    pub async fn send_text_mail(
        &self,
        sender: MailAddress,
        receivers: &[MailAddress],
        subject: &str,
        content: &str,
    ) -> Result<(), SendError> {
        let recipients = valid_mailboxes(receivers.iter());
        if recipients.is_empty() {
            return Err(SendError::NoRecipients);
        }

        let mut message_builder = Message::builder()
            .sender(to_mailbox(&self.owner)?)
            .from(to_mailbox(&sender)?)
            .subject(subject)
            .header(ContentType::TEXT_PLAIN)
            .raw_header(raw_header(CONTROL_HEADER, "yes")?)
            .raw_header(raw_header("Auto-Submitted", "auto-generated")?);
        for recipient in recipients {
            message_builder = message_builder.bcc(recipient);
        }

        let message = message_builder.body(content.to_owned())?;

        self.transport.send(message).await?;

        Ok(())
    }

    /// Returns the recipients that were skipped because we cannot send to
    /// their address.
    pub async fn forward(
        &self,
        list: &impl Mailinglist,
        raw: &[u8],
        mut forward: Forward,
    ) -> Result<Vec<MailAddress>, SendError> {
        if let Some(original) = &forward.remember {
            let ident = self.store.store(original).await?;
            forward.from = forward.from.set_ident(Some(ident));
        }

        let info = ListInfo {
            address: list.address(),
            owner: self.owner.clone(),
        };
        let message = rewrite(raw, &info, &forward)?;

        let (recipients, skipped) = valid_addresses(forward.recipients.iter());

        if recipients.is_empty() {
            return Err(SendError::NoRecipients);
        }
        // Bounces are forwarded with the empty sender as well, so a bounce of the
        // forward does not loop back to the list.
        let envelope_from = if forward.null_sender {
            None
        } else {
            Some(to_address(&self.owner)?)
        };
        let envelope = lettre::address::Envelope::new(envelope_from, recipients)?;
        self.transport.send_raw(&envelope, &message).await?;
        Ok(skipped)
    }
}

fn raw_header(name: &str, value: &str) -> Result<HeaderValue, SendError> {
    let name = HeaderName::new_from_ascii(name.to_string()).map_err(RewriteError::from)?;
    Ok(HeaderValue::new(name, value.to_string()))
}

/// Our mail library is stricter than [`MailAddress`], so an address that
/// parses can still be one we cannot send to.
pub fn check_sendable(address: &MailAddress) -> Result<(), String> {
    to_address(address).map(|_| ()).map_err(|e| e.to_string())
}

/// Remove duplicates and invalid addresses, such that a single invalid address does not
/// block all receivers.
/// Returns the skipped invalid ones as well, so they can be reported.
fn valid_addresses<'a>(
    addresses: impl Iterator<Item = &'a MailAddress>,
) -> (Vec<Address>, Vec<MailAddress>) {
    let mut result: Vec<Address> = vec![];
    let mut skipped = vec![];
    for address in addresses {
        match to_address(address) {
            Ok(converted) if !result.contains(&converted) => result.push(converted),
            Ok(_) => {}
            Err(e) => {
                warn!("Skipping invalid recipient {address}: {e}");
                skipped.push(address.clone());
            }
        }
    }
    (result, skipped)
}

/// Like [`valid_addresses`], keeping the display names.
fn valid_mailboxes<'a>(
    addresses: impl Iterator<Item = &'a MailAddress>,
) -> Vec<lettre::message::Mailbox> {
    let mut result: Vec<lettre::message::Mailbox> = vec![];
    for address in addresses {
        match to_mailbox(address) {
            Ok(mailbox) if !result.iter().any(|m| m.email == mailbox.email) => result.push(mailbox),
            Ok(_) => {}
            Err(e) => warn!("Skipping invalid recipient {address}: {e}"),
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_and_duplicate_recipients_are_skipped() {
        let addresses = [
            MailAddress::new("a@example.org").unwrap(),
            MailAddress::new("not valid@example.org").unwrap(),
            MailAddress::new("a@example.org").unwrap(),
            MailAddress::new("b@example.org").unwrap(),
        ];
        let (valid, skipped) = valid_addresses(addresses.iter());
        let valid: Vec<String> = valid.iter().map(ToString::to_string).collect();
        assert_eq!(valid, ["a@example.org", "b@example.org"]);
        assert_eq!(skipped, [addresses[1].clone()]);
        assert!(check_sendable(&addresses[0]).is_ok());
        assert!(check_sendable(&addresses[1]).is_err());
        assert_eq!(valid_mailboxes(addresses.iter()).len(), 2);
    }
}

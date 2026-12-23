mod rewrite;
mod smtp;

use crate::headers::CONTROL_HEADER;
use crate::interface::{ListRequest, MailAddress, Mailinglist};
use crate::logic::{Forward, list_marker};
use crate::sender::rewrite::to_mailbox;
use lettre::Message;
use lettre::address::Address;
use lettre::message::header::{ContentType, HeaderName, HeaderValue};
use lettre::transport::smtp::client::AsyncSmtpConnection;
use rewrite::{ListInfo, RewriteError, rewrite, to_address};
pub use smtp::{Connector, ConnectorError, SmtpError};
use tracing::warn;

#[derive(Debug, thiserror::Error)]
pub enum SendError {
    #[error(transparent)]
    Rewrite(#[from] RewriteError),
    #[error("Invalid envelope: {0}")]
    Envelope(#[from] lettre::error::Error),
    #[error("No recipients")]
    NoRecipients,
    #[error("SMTP error: {0}")]
    Smtp(#[from] SmtpError),
    #[error("The SMTP server refused everyone: {0}")]
    AllRefused(SmtpError),
}

impl SendError {
    /// Whether trying again cannot help.
    pub fn is_permanent(&self) -> bool {
        match self {
            SendError::Rewrite(_) | SendError::Envelope(_) | SendError::NoRecipients => true,
            SendError::Smtp(e) | SendError::AllRefused(e) => e.is_permanent(),
        }
    }
}

/// The most recipients in one SMTP transaction. Relays limit this (postfix:
/// `smtpd_recipient_limit`, 1000 by default) and refuse the rest for now, so
/// larger lists are sent in batches, well below postfix's default.
pub const MAX_RECIPIENTS: usize = 500;

/// What became of the recipients of a forward.
#[derive(Debug, Default)]
pub struct Delivery {
    /// Got the mail.
    pub sent: Vec<MailAddress>,
    /// Refused by the SMTP server for now (`4xx`), worth another try.
    pub deferred: Vec<(MailAddress, String)>,
    /// Refused by the SMTP server for good (`5xx`).
    pub refused: Vec<(MailAddress, String)>,
    /// Addresses we cannot send to at all.
    pub skipped: Vec<MailAddress>,
}

/// A forward that failed. Some batches may have been sent before.
#[derive(Debug, thiserror::Error)]
#[error("{error}")]
pub struct ForwardError {
    /// What became of the recipients up to the error. Those of the failed
    /// batch and later are in none of the lists.
    pub delivery: Box<Delivery>,
    #[source]
    pub error: SendError,
}

impl<E: Into<SendError>> From<E> for ForwardError {
    fn from(error: E) -> Self {
        ForwardError {
            delivery: Box::default(),
            error: error.into(),
        }
    }
}

pub struct Sender {
    connector: Connector,
    /// Who is responsible for the lists and gets their bounces and requests.
    owner: MailAddress,
    /// See [`MAX_RECIPIENTS`].
    max_recipients: usize,
}

impl Sender {
    pub fn new(owner: MailAddress, connector: Connector) -> Self {
        Self {
            connector,
            owner,
            max_recipients: MAX_RECIPIENTS,
        }
    }

    /// `smtp_url` as accepted by [`Connector::from_url`].
    pub fn from_url(owner: MailAddress, smtp_url: &str) -> Result<Self, ConnectorError> {
        Ok(Self::new(owner, Connector::from_url(smtp_url)?))
    }

    /// Sends in batches of at most `max_recipients` instead of [`MAX_RECIPIENTS`].
    pub fn with_max_recipients(mut self, max_recipients: usize) -> Self {
        self.max_recipients = max_recipients.max(1);
        self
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

        let addresses: Vec<Address> = recipients.iter().map(|m| m.email.clone()).collect();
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

        let message = message_builder.body(content.to_owned())?.formatted();

        let from = to_address(&self.owner)?;
        let mut connection = self.connector.connect().await?;
        let result = smtp::transaction(&mut connection, Some(&from), &addresses, &message).await;
        quit(connection).await;
        let answers = result?;
        for (index, error) in answers.deferred.iter().chain(&answers.refused) {
            warn!(
                "{} did not get the notification: {error}",
                addresses[*index]
            );
        }
        match answers.accepted.is_empty() {
            false => Ok(()),
            true => Err(first_refusal(answers)),
        }
    }

    /// Sends in batches of at most [`MAX_RECIPIENTS`], see there, and reports
    /// on each recipient. Stops at the first batch that fails as a whole.
    pub async fn forward(
        &self,
        list: &impl Mailinglist,
        raw: &[u8],
        forward: &Forward,
    ) -> Result<Delivery, ForwardError> {
        let info = ListInfo {
            address: list.public_address(),
            owner: self.owner.clone(),
            marker: list_marker(list),
            help_subject: list.request_subject(ListRequest::Help),
            subscribe_subject: list.request_subject(ListRequest::Subscribe),
            unsubscribe_subject: list.request_subject(ListRequest::Unsubscribe),
        };
        let message = rewrite(raw, &info, forward)?;

        let (recipients, skipped) = valid_addresses(forward.recipients.iter());

        if recipients.is_empty() {
            return Err(SendError::NoRecipients.into());
        }
        // Bounces are forwarded with the empty sender as well, so a bounce of the
        // forward does not loop back to the list.
        let envelope_from = if forward.null_sender {
            None
        } else {
            Some(to_address(&self.owner)?)
        };
        let mut delivery = Delivery {
            skipped,
            ..Delivery::default()
        };
        let mut connection = match self.connector.connect().await {
            Ok(connection) => connection,
            Err(e) => {
                return Err(ForwardError {
                    delivery: Box::new(delivery),
                    error: e.into(),
                });
            }
        };
        let mut failure = None;
        for batch in recipients.chunks(self.max_recipients) {
            let addresses: Vec<Address> = batch.iter().map(|(_, a)| a.clone()).collect();
            let answers = smtp::transaction(
                &mut connection,
                envelope_from.as_ref(),
                &addresses,
                &message,
            )
            .await;
            let answers = match answers {
                Ok(answers) => answers,
                Err(e) => {
                    failure = Some(e);
                    break;
                }
            };
            let recipient = |index: usize| batch[index].0.clone();
            delivery
                .sent
                .extend(answers.accepted.iter().map(|&i| recipient(i)));
            delivery.deferred.extend(
                answers
                    .deferred
                    .into_iter()
                    .map(|(i, e)| (recipient(i), e.to_string())),
            );
            delivery.refused.extend(
                answers
                    .refused
                    .into_iter()
                    .map(|(i, e)| (recipient(i), e.to_string())),
            );
        }
        quit(connection).await;
        match failure {
            Some(error) => Err(ForwardError {
                delivery: Box::new(delivery),
                error: error.into(),
            }),
            None => Ok(delivery),
        }
    }
}

/// Says goodbye, but the mail is sent already, so a failure does not matter.
async fn quit(mut connection: AsyncSmtpConnection) {
    // A broken connection might never answer.
    match tokio::time::timeout(std::time::Duration::from_secs(10), connection.quit()).await {
        Ok(Ok(_)) => {}
        Ok(Err(e)) => tracing::debug!("Could not close the SMTP connection: {e}"),
        Err(_) => tracing::debug!("No answer to QUIT"),
    }
}

/// Why nobody got the mail. Without anyone deferred, the refusal is final.
fn first_refusal(answers: smtp::Recipients) -> SendError {
    let deferred = answers.deferred.into_iter().next();
    let refused = answers.refused.into_iter().next();
    match (deferred, refused) {
        (Some((_, e)), _) => SendError::Smtp(e),
        (None, Some((_, e))) => SendError::AllRefused(e),
        (None, None) => SendError::NoRecipients,
    }
}

fn raw_header(name: &str, value: &str) -> Result<HeaderValue, SendError> {
    let name = HeaderName::new_from_ascii(name.to_string()).map_err(RewriteError::from)?;
    Ok(HeaderValue::new(name, value.to_string()))
}

/// Whether `address` is already in `addresses`, ignoring case like
/// [`MailAddress`] does.
fn contains_address(addresses: &[Address], address: &Address) -> bool {
    let text = |address: &Address| -> String { address.to_string() };
    addresses
        .iter()
        .any(|known| text(known).eq_ignore_ascii_case(&text(address)))
}

/// Our mail library is stricter than [`MailAddress::new`], so an address
/// that parses can still be one we cannot send to.
pub fn check_sendable(address: &MailAddress) -> Result<(), String> {
    to_address(address).map(|_| ()).map_err(|e| e.to_string())
}

/// Remove duplicates and invalid addresses, such that a single invalid address does not
/// block all receivers.
/// Returns the skipped invalid ones as well, so they can be reported.
fn valid_addresses<'a>(
    addresses: impl Iterator<Item = &'a MailAddress>,
) -> (Vec<(MailAddress, Address)>, Vec<MailAddress>) {
    let mut result: Vec<(MailAddress, Address)> = vec![];
    let mut skipped = vec![];
    for address in addresses {
        match to_address(address) {
            Ok(converted) if !result.iter().any(|(known, _)| known == address) => {
                result.push((address.clone(), converted))
            }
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
            Ok(mailbox) => {
                let known: Vec<Address> = result.iter().map(|m| m.email.clone()).collect();
                if !contains_address(&known, &mailbox.email) {
                    result.push(mailbox)
                }
            }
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
            MailAddress::new("not..valid@example.org").unwrap(),
            MailAddress::new("a@example.org").unwrap(),
            MailAddress::new("A@Example.org").unwrap(),
            MailAddress::new("b@example.org").unwrap(),
        ];
        let (valid, skipped) = valid_addresses(addresses.iter());
        let valid: Vec<String> = valid.iter().map(|(_, a)| a.to_string()).collect();
        assert_eq!(valid, ["a@example.org", "b@example.org"]);
        assert_eq!(skipped, [addresses[1].clone()]);
        assert!(check_sendable(&addresses[0]).is_ok());
        assert!(check_sendable(&addresses[1]).is_err());
        assert_eq!(valid_mailboxes(addresses.iter()).len(), 2);
    }
}

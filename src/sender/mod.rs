mod rewrite;

use crate::idents::{IdentStore, IdentStoreError};
use crate::interface::{MailAddress, Mailinglist};
use crate::logic::Forward;
use crate::sender::rewrite::to_mailbox;
use lettre::address::Address;
use lettre::message::header::ContentType;
use lettre::transport::smtp::Error as SmtpError;
use lettre::{AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};
use rewrite::{ListInfo, RewriteError, rewrite, to_address};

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
}

/// Sends forwarded mails via smtp. Stores the originals we want to be able to
/// reply to.
pub struct Sender {
    transport: AsyncSmtpTransport<Tokio1Executor>,
    store: IdentStore,
    /// Used as envelope sender and in the `List-*` headers.
    owner: MailAddress,
}

impl Sender {
    pub fn new(host: &str, port: u16, owner: MailAddress, store: IdentStore) -> Self {
        let transport = AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(host)
            .port(port)
            .build();
        Self {
            transport,
            store,
            owner,
        }
    }
    pub async fn send_text_mail(
        &self,
        sender: MailAddress,
        receivers: &[MailAddress],
        subject: &str,
        content: &str,
    ) -> Result<(), SendError> {
        let recipients = convert_addresses(receivers.iter())?;
        if recipients.is_empty() {
            return Err(SendError::NoRecipients);
        }

        let mut message_builder = Message::builder()
            .sender(to_mailbox(&self.owner)?)
            .from(to_mailbox(&sender)?)
            .subject(subject)
            .header(ContentType::TEXT_PLAIN);
        for recv in receivers {
            message_builder = message_builder.bcc(to_mailbox(recv)?);
        }

        let message = message_builder.body(content.to_owned())?;

        self.transport.send(message).await?;

        Ok(())
    }

    /// Forwards the raw mail as described by `forward`.
    pub async fn forward(
        &self,
        list: &impl Mailinglist,
        raw: &[u8],
        mut forward: Forward,
    ) -> Result<(), SendError> {
        if let Some(original) = &forward.remember {
            let ident = self.store.store(original).await?;
            forward.from = forward.from.set_ident(Some(ident));
        }

        let info = ListInfo {
            address: list.address(),
            owner: self.owner.clone(),
        };
        let message = rewrite(raw, &info, &forward)?;

        let recipients = convert_addresses(forward.to.iter().chain(&forward.bcc))?;
        dbg!(&recipients);

        if recipients.is_empty() {
            return Err(SendError::NoRecipients);
        }
        let envelope = lettre::address::Envelope::new(Some(to_address(&self.owner)?), recipients)?;
        self.transport.send_raw(&envelope, &message).await?;
        Ok(())
    }
}

fn convert_addresses<'a>(
    addresses: impl Iterator<Item = &'a MailAddress>,
) -> Result<Vec<Address>, SendError> {
    let mut result: Vec<Address> = vec![];
    for address in addresses {
        let converted = to_address(address).map_err(SendError::from)?;
        if !result.contains(&converted) {
            result.push(converted)
        }
    }
    Ok(result)
}

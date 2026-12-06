mod rewrite;

use crate::idents::{IdentStore, IdentStoreError};
use crate::interface::{MailAddress, Mailinglist};
use crate::logic::Forward;
use lettre::address::Address;
use lettre::transport::smtp::Error as SmtpError;
use lettre::{AsyncSmtpTransport, AsyncTransport, Tokio1Executor};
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

        let mut recipients: Vec<Address> = vec![];
        for address in forward.to.iter().chain(&forward.bcc) {
            let address = to_address(address).map_err(SendError::from)?;
            if !recipients.contains(&address) {
                recipients.push(address);
            }
        }
        dbg!(&recipients);
        if recipients.is_empty() {
            return Err(SendError::NoRecipients);
        }
        let envelope = lettre::address::Envelope::new(Some(to_address(&self.owner)?), recipients)?;
        self.transport.send_raw(&envelope, &message).await?;
        Ok(())
    }
}

use crate::interface::{MailAddress, Mailinglist};
use mail_parser::Headers;
use std::marker::PhantomData;
use std::path::{Path, PathBuf};
use thiserror::Error;

/// sans-io shaped state machine that handles the logic
pub struct Forwarder<M> {
    _phantom_mail: PhantomData<M>,
}

#[derive(Debug, PartialEq, Eq, Clone)]
pub enum Action {
    Forward {
        from: MailAddress,
        to: Vec<MailAddress>,
        bcc: Vec<MailAddress>,
        reply_to: Vec<MailAddress>,
        x_original_from: Option<MailAddress>,
    },
    HoldForModeration {
        moderator: Vec<MailAddress>,
    },
    ForwardWithIdent {},
}

#[derive(Debug, PartialEq, Eq, Clone, thiserror::Error)]
pub enum ProcessingError {
    #[error("Missing from header")]
    MissingFrom,
    #[error("Multiple from header entries")]
    MultipleFrom,
}

impl<M> Forwarder<M>
where
    M: Mailinglist,
{
    fn handle_with_replies(
        mailing_list: M,
        headers: Headers,
        from: MailAddress,
    ) -> Result<Vec<Action>, ProcessingError> {
        match from.ident() {
            Some(_ident) => {
                if !mailing_list.allows_replier(&from) {
                    return Ok(vec![Action::HoldForModeration {
                        moderator: mailing_list.moderators(),
                    }]);
                }
                let original = todo!("We need to get the orignal email");
                let new_from = mailing_list
                    .header_from_address()
                    .set_display_name(Some(mailing_list.reply_displayname(&from)));
                Ok(vec![Action::Forward {
                    from: new_from,
                    to: original,
                    bcc: mailing_list
                        .receivers()
                        .into_iter()
                        .filter(|addr| *addr != from)
                        .collect(),
                    reply_to: vec![],
                    x_original_from: Some(from),
                }])
            }
            None => {
                // TODO: generate ident
                Ok(vec![Action::ForwardWithIdent {}])
            }
        }
    }
    pub fn process(
        mailing_list: M,
        headers: Headers,
    ) -> Result<Vec<Action>, ProcessingError> {
        let to_mail_address = |mbox: mail_parser::Mailbox| {
            let address = mbox.address()?;
            MailAddress::with_name(mbox.name().unwrap_or_default(), address).ok()
        };

        let mut from_iter = headers
            .from()
            .ok_or(ProcessingError::MissingFrom)?
            .mailboxes()
            .filter_map(to_mail_address);

        let from = from_iter.next().ok_or(ProcessingError::MissingFrom)?;
        if from_iter.next().is_some() {
            return Err(ProcessingError::MultipleFrom);
        }

        let reply_to = mailing_list
            .reply_to_original()
            .then_some(headers.reply_to())
            .flatten()
            .map(|it| it.mailboxes().filter_map(to_mail_address).collect())
            .unwrap_or_default();

        if !mailing_list.allows_sender(&from) {
            return Ok(vec![Action::HoldForModeration {
                moderator: mailing_list.moderators(),
            }]);
        }

        if mailing_list.supports_replies() {
            Self::handle_with_replies(mailing_list, headers, from)
        } else {
            Ok(vec![Action::Forward{
                from: mailing_list.header_from_address(),
                to: mailing_list.receivers(),
                bcc: vec![],
                reply_to,
                x_original_from: Some(from),
            }])
        }
    }
}

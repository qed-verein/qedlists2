use crate::interface::{ForwardableAddress, Mailinglist};
use lettre::error::Error::MissingFrom;
use mail_parser::Headers;
use std::marker::PhantomData;
use std::path::{Path, PathBuf};
use thiserror::Error;

/// sans-io shaped state machine that handles the logic
pub struct Forwarder<M> {
    _phantom_mail: PhantomData<M>,
}

#[derive(Debug, PartialEq, Eq, Clone)]
pub enum Action<MailAddress> {
    Forward {
        from: MailAddress,
        to: Vec<MailAddress>,
        bcc: Vec<MailAddress>,
        reply_to: Option<MailAddress>,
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
        from: M::MailAddress,
    ) -> Result<Vec<Action<<M as Mailinglist>::MailAddress>>, ProcessingError> {
        match from.get_identifier() {
            Some(ident) => {
                if !mailing_list.allows_replier(from) {
                    return Ok(vec![Action::HoldForModeration {
                        moderator: mailing_list.moderators(),
                    }]);
                }
                let original = todo!("We need to get the orignal email");
                // TODO: This is shit
                let new_from = M::MailAddress::try_from_name_and_address(
                    mailing_list.reply_displayname(from),
                    mailing_list.header_from_address().display(),
                )
                .unwrap();
                Ok(vec![Action::Forward {
                    from: new_from,
                    to: original,
                    bcc: mailing_list
                        .receivers()
                        .into_iter()
                        .filter(|addr| *addr != from)
                        .collect(),
                    reply_to: None,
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
    ) -> Result<Vec<Action<<M as Mailinglist>::MailAddress>>, ProcessingError> {
        let mut from_iter = headers
            .from()
            .ok_or(ProcessingError::MissingFrom)?
            .mailboxes()
            .filter_map(|mbox| {
                mbox.address()
                    .map(|arg0: &str| M::MailAddress::try_from_address(arg0.into()))
            })
            .flatten();

        let from = from_iter.next().ok_or(ProcessingError::MissingFrom)?;
        if from_iter.next().is_some() {
            return Err(ProcessingError::MultipleFrom);
        }

        let reply_to: Vec<_> = mailing_list
            .reply_to_original()
            .then_some(headers.reply_to())
            .flatten()
            .map(|it| {
                it.mailboxes().map(|mbox| {
                    mbox.address()
                        .map(|addr| M::MailAddress::try_from_address(addr.into()))
                })
            })
            .iter()
            .collect();

        if !mailing_list.allows_sender(&from) {
            return Ok(vec![Action::HoldForModeration {
                moderator: mailing_list.moderators(),
            }]);
        }

        if mailing_list.supports_replies() {
            Self::handle_with_replies(mailing_list, headers, from)
        } else {
            Ok(vec![Action::Forward {
                from: mailing_list.header_from_address(),
                to: mailing_list.receivers(),
                bcc: vec![],
                reply_to: Some(reply_to),
                x_original_from: Some(from),
            }])
        }
    }
}

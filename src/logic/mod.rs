use crate::interface::Mailinglist;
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
        reply_to: Option<MailAddress>,
        x_original_from: Option<MailAddress>,
    },
    HoldForModeration {
        moderator: Vec<MailAddress>,
    },
    ForwardWithIdent {},
}

#[derive(Debug, PartialEq, Eq, Clone, Error)]
pub enum ProcessingError {}

impl<M> Forwarder<M>
where
    M: Mailinglist,
{
    pub fn process(
        mailing_list: M,
        _mail_path: impl AsRef<Path>,
    ) -> Result<Vec<Action<<M as Mailinglist>::MailAddress>>, ProcessingError> {
        Ok(vec![Action::Forward {
            from: mailing_list.header_from_address(),
            to: mailing_list.receivers(),
            reply_to: None,
            x_original_from: None,
        }])
    }
}

use super::error::Error;
use super::mailinglist::*;
use crate::interface::{ListSource, LoadedList, Lookup, MailAddress, UnsendableAddress};
use sqlx::MySqlPool;

pub struct QedListSource {
    pub pool: MySqlPool,
    pub domains: Domains,
    /// Whether we can send to an address. Passed in so this module does not
    /// depend on how we send.
    pub sendable: SendableCheck,
}

pub type SendableCheck = fn(&MailAddress) -> Result<(), String>;

impl ListSource for QedListSource {
    type List = QEDMailinglist;
    type Error = sqlx::Error;

    async fn lookup(&self, mailbox: &str) -> Result<Lookup<QEDMailinglist>, sqlx::Error> {
        match query_mailinglist(&self.pool, mailbox, &self.domains, self.sendable).await {
            Ok(Some(loaded)) => Ok(Lookup::Found(loaded)),
            Ok(None) => Ok(Lookup::Missing),
            // e.g. an unknown kind
            Err(Error::SqlError(e @ sqlx::Error::ColumnDecode { .. })) => {
                Ok(Lookup::Invalid(e.to_string()))
            }
            Err(Error::SqlError(e)) => Err(e),
            Err(e) => Ok(Lookup::Invalid(e.to_string())),
        }
    }
}

#[derive(Debug, Default)]
struct RawSubscriptions {
    pub receivers: Vec<String>,
    pub senders: Vec<String>,
    pub moderators: Vec<String>,
}

async fn query_mailinglist(
    pool: &MySqlPool,
    name: &str,
    domains: &Domains,
    sendable: SendableCheck,
) -> Result<Option<LoadedList<QEDMailinglist>>, Error> {
    let result = sqlx::query!(
        r#"SELECT id, kind AS "kind: Kind", moderation_state AS "moderation_state: ModerationState", title, sender_display_name FROM mailinglists WHERE title = ?"#,
        &name
    )
    .fetch_optional(pool)
    .await?;
    let Some(result) = result else {
        return Ok(None);
    };

    let kind = result.kind;

    let (address, from_address) = list_addresses(kind, name, domains)?;

    // The `-teilis` list sends from the orgas list, so without a name of its
    // own it is shown as that list and not as `-teilis`.
    let displayname = result.sender_display_name.unwrap_or_else(|| match kind {
        Kind::Participants => from_address.local_part().to_string(),
        _ => name.into(),
    });

    let mut invalid_addresses = vec![];
    let mut check = |raw| sendable_addresses(raw, sendable, &mut invalid_addresses);
    let subscriptions = query_subscriptions(pool, result.id).await?;
    let receivers = check(subscriptions.receivers);
    let senders = check(subscriptions.senders);
    let moderators = check(subscriptions.moderators);

    let list = QEDMailinglist {
        id: result.id,
        kind,
        moderation_state: result.moderation_state,
        senders,
        receivers,
        moderators,
        address,
        from_address,
        display_name: displayname,
    };
    Ok(Some(LoadedList {
        list,
        invalid_addresses,
    }))
}

/// Invalid addresses are left out instead of failing the whole list, and
/// collected so they can be reported. A `NULL` address is a subscription
/// without an address, not an error.
fn sendable_addresses(
    raw: Vec<String>,
    sendable: SendableCheck,
    invalid: &mut Vec<UnsendableAddress>,
) -> Vec<MailAddress> {
    let mut result = vec![];
    for address in raw {
        let checked = MailAddress::new(&address)
            .map_err(|e| e.to_string())
            .and_then(|parsed| sendable(&parsed).map(|()| parsed));
        match checked {
            Ok(parsed) => result.push(parsed),
            Err(reason) => {
                if !invalid.iter().any(|known| known.address == address) {
                    invalid.push(UnsendableAddress { address, reason });
                }
            }
        }
    }
    result
}

async fn query_subscriptions(
    pool: &MySqlPool,
    id: i64,
) -> Result<RawSubscriptions, sqlx::error::Error> {
    let rows = sqlx::query!(
        "SELECT email_address, as_sender, as_receiver, as_moderator FROM all_subscriptions WHERE all_subscriptions.mailinglist_id = ?",
        id
    )
    .fetch_all(pool)
    .await?;

    let mut result: RawSubscriptions = Default::default();

    for row in rows {
        let Some(address) = row.email_address else {
            continue;
        };
        if row.as_sender == Some(1) {
            result.senders.push(address.clone());
        }
        if row.as_moderator == Some(1) {
            result.moderators.push(address.clone());
        }
        if row.as_receiver == Some(1) {
            result.receivers.push(address);
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Stands in for the sender's check: refuses addresses with a space.
    fn no_spaces(address: &MailAddress) -> Result<(), String> {
        if address.address().contains(' ') {
            Err("space".into())
        } else {
            Ok(())
        }
    }

    #[test]
    fn invalid_addresses_are_collected_once() {
        let mut invalid = vec![];
        let raw = |list: &[&str]| list.iter().map(|a| a.to_string()).collect();
        let valid = sendable_addresses(
            raw(&["a@example.org", "no address", "b c@d.e"]),
            no_spaces,
            &mut invalid,
        );
        assert_eq!(valid, [MailAddress::new("a@example.org").unwrap()]);
        sendable_addresses(raw(&["b c@d.e"]), no_spaces, &mut invalid);
        let addresses: Vec<&str> = invalid.iter().map(|i| i.address.as_str()).collect();
        assert_eq!(addresses, ["no address", "b c@d.e"]);
    }
}

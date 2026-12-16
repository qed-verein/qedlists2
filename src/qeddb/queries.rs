use super::mailinglist::*;
use crate::interface::MailAddress;
use crate::sender::check_sendable;
use sqlx::MySqlPool;

pub async fn query_mailinglist(
    pool: &MySqlPool,
    name: &str,
    domains: &Domains,
) -> Result<QEDMailinglist, super::error::Error> {
    let result = sqlx::query!(
        r#"SELECT id, kind AS "kind: Kind", moderation_state AS "moderation_state: ModerationState", title, sender_display_name FROM mailinglists WHERE title = ?"#,
        &name
    )
    .fetch_one(pool)
    .await?;

    let kind = result.kind;

    let displayname = result.sender_display_name.unwrap_or_else(|| name.into());

    let (address, from_address) = list_addresses(kind, &name, domains)?;

    let mut invalid_addresses = vec![];
    let mut check = |raw| sendable_addresses(raw, &mut invalid_addresses);
    let receivers = check(query_receivers(pool, result.id).await?);
    let senders = check(query_senders(pool, result.id).await?);
    let moderators = check(query_moderators(pool, result.id).await?);

    Ok(QEDMailinglist {
        id: result.id,
        kind: kind,
        moderation_state: result.moderation_state,
        senders,
        receivers,
        moderators,
        address,
        from_address,
        display_name: displayname,
        invalid_addresses,
    })
}

/// Invalid addresses are left out instead of failing the whole list, and
/// collected so they can be reported. A `NULL` address is a subscription
/// without an address, not an error.
fn sendable_addresses(raw: Vec<String>, invalid: &mut Vec<UnsendableAddress>) -> Vec<MailAddress> {
    let mut result = vec![];
    for address in raw {
        let checked = MailAddress::new(&address)
            .map_err(|e| e.to_string())
            .and_then(|parsed| check_sendable(&parsed).map(|()| parsed));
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

async fn query_receivers(pool: &MySqlPool, id: i64) -> Result<Vec<String>, sqlx::error::Error> {
    let result = sqlx::query!(
        "SELECT email_address FROM all_subscriptions WHERE all_subscriptions.mailinglist_id = ? AND as_receiver = 1",
        id
    ).fetch_all(pool).await?;

    Ok(result
        .into_iter()
        .filter_map(|it| it.email_address)
        .collect())
}

async fn query_senders(pool: &MySqlPool, id: i64) -> Result<Vec<String>, sqlx::error::Error> {
    let result = sqlx::query!(
        "SELECT email_address FROM all_subscriptions WHERE all_subscriptions.mailinglist_id = ? AND as_sender = 1",
        id
    ).fetch_all(pool).await?;

    Ok(result
        .into_iter()
        .filter_map(|it| it.email_address)
        .collect())
}

async fn query_moderators(pool: &MySqlPool, id: i64) -> Result<Vec<String>, sqlx::error::Error> {
    let result = sqlx::query!(
        "SELECT email_address FROM all_subscriptions WHERE all_subscriptions.mailinglist_id = ? AND as_moderator = 1",
        id
    ).fetch_all(pool).await?;

    Ok(result
        .into_iter()
        .filter_map(|it| it.email_address)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_addresses_are_collected_once() {
        let mut invalid = vec![];
        let raw = |list: &[&str]| list.iter().map(|a| a.to_string()).collect();
        let valid = sendable_addresses(
            raw(&["a@example.org", "no address", "b c@d.e"]),
            &mut invalid,
        );
        assert_eq!(valid, [MailAddress::new("a@example.org").unwrap()]);
        sendable_addresses(raw(&["b c@d.e"]), &mut invalid);
        let addresses: Vec<&str> = invalid.iter().map(|i| i.address.as_str()).collect();
        assert_eq!(addresses, ["no address", "b c@d.e"]);
    }
}

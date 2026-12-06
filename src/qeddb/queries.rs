use super::error::Error;
use super::mailinglist::*;
use crate::interface::MailAddress;
use sqlx::MySqlPool;

pub async fn query_mailinglist(
    pool: &MySqlPool,
    name: String,
) -> Result<QEDMailinglist, super::error::Error> {
    let result = sqlx::query!(
        r#"SELECT id, kind AS "kind: Kind", moderation_state AS "moderation_state: ModerationState", title, sender_display_name, public_email_address FROM mailinglists WHERE title = ?"#,
        &name
    )
    .fetch_one(pool)
    .await?;

    let kind = result.kind;

    let displayname = result
        .sender_display_name
        .ok_or(Error::MissingDisplayname(name.clone()))?;

    let (address, from_address) =
        list_addresses(kind, &name, result.public_email_address.as_deref())?;

    let receivers = query_receivers(pool, result.id).await?;
    let senders = query_senders(pool, result.id).await?;
    let moderators = query_moderators(pool, result.id).await?;

    let senders = match kind {
        Kind::Function | Kind::Orgas => AddressFilter::Anyone,
        _ => AddressFilter::List(senders),
    };

    Ok(QEDMailinglist {
        id: result.id,
        kind: kind,
        moderation_state: result.moderation_state,
        senders,
        receivers: receivers,
        moderators: moderators,
        address,
        from_address,
        display_name: displayname,
    })
}

async fn query_receivers(
    pool: &MySqlPool,
    id: i64,
) -> Result<Vec<MailAddress>, sqlx::error::Error> {
    let result = sqlx::query!(
        "SELECT email_address FROM all_subscriptions WHERE all_subscriptions.mailinglist_id = ? AND as_receiver = 1",
        id
    ).fetch_all(pool).await?;

    Ok(result
        .into_iter()
        .filter_map(|it| it.email_address.and_then(|a| MailAddress::new(&a).ok()))
        .collect::<Vec<MailAddress>>())
}

async fn query_senders(pool: &MySqlPool, id: i64) -> Result<Vec<MailAddress>, sqlx::error::Error> {
    let result = sqlx::query!(
        "SELECT email_address FROM all_subscriptions WHERE all_subscriptions.mailinglist_id = ? AND as_sender = 1",
        id
    ).fetch_all(pool).await?;

    Ok(result
        .into_iter()
        .filter_map(|it| it.email_address.and_then(|a| MailAddress::new(&a).ok()))
        .collect::<Vec<MailAddress>>())
}

async fn query_moderators(
    pool: &MySqlPool,
    id: i64,
) -> Result<Vec<MailAddress>, sqlx::error::Error> {
    let result = sqlx::query!(
        "SELECT email_address FROM all_subscriptions WHERE all_subscriptions.mailinglist_id = ? AND as_moderator = 1",
        id
    ).fetch_all(pool).await?;

    Ok(result
        .into_iter()
        .filter_map(|it| it.email_address.and_then(|a| MailAddress::new(&a).ok()))
        .collect::<Vec<MailAddress>>())
}

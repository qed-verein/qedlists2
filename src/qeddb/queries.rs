use super::error::Error;
use super::mailinglist::*;
use sqlx::MySqlPool;

pub async fn query_mailinglist(
    pool: &MySqlPool,
    name: String,
) -> Result<QEDMailinglist, super::error::Error> {
    let result = sqlx::query!(
        "SELECT id, kind, title, sender_display_name, public_email_address FROM mailinglists WHERE title = ?",
        &name
    )
    .fetch_one(pool)
    .await?;

    let kind = Kind::try_from(result.kind).map_err(|it| Error::InvalidKind {
        kind: it,
        name: name.clone(),
    })?;

    let displayname = result
        .sender_display_name
        .ok_or(Error::MissingDisplayname(name.clone()))?;

    let email_address = result
        .public_email_address
        .ok_or(Error::MissingAddress(name.clone()))?;

    let address =
        QEDMailAddress::init(displayname, email_address.clone()).ok_or(Error::InvalidAddress {
            address: email_address,
            name: name.clone(),
        })?;

    let receivers = query_receivers(pool, result.id).await?;
    let senders = query_senders(pool, result.id).await?;
    let moderators = query_moderators(pool, result.id).await?;

    Ok(QEDMailinglist {
        id: result.id,
        kind: kind,
        senders: AddressFilter::List(senders),
        receivers: receivers,
        moderators: moderators,
        address: address,
    })
}

async fn query_receivers(
    pool: &MySqlPool,
    id: i64,
) -> Result<Vec<QEDMailAddress>, sqlx::error::Error> {
    let result = sqlx::query!(
        "SELECT email_address FROM all_subscriptions WHERE all_subscriptions.mailinglist_id = ? AND as_receiver = 1",
        id
    ).fetch_all(pool).await?;

    Ok(result
        .into_iter()
        .filter_map(|it| it.email_address.map(QEDMailAddress::init_no_name).flatten())
        .collect::<Vec<QEDMailAddress>>())
}

async fn query_senders(
    pool: &MySqlPool,
    id: i64,
) -> Result<Vec<QEDMailAddress>, sqlx::error::Error> {
    let result = sqlx::query!(
        "SELECT email_address FROM all_subscriptions WHERE all_subscriptions.mailinglist_id = ? AND as_sender = 1",
        id
    ).fetch_all(pool).await?;

    Ok(result
        .into_iter()
        .filter_map(|it| it.email_address.map(QEDMailAddress::init_no_name).flatten())
        .collect::<Vec<QEDMailAddress>>())
}

async fn query_moderators(
    pool: &MySqlPool,
    id: i64,
) -> Result<Vec<QEDMailAddress>, sqlx::error::Error> {
    let result = sqlx::query!(
        "SELECT email_address FROM all_subscriptions WHERE all_subscriptions.mailinglist_id = ? AND as_moderator = 1",
        id
    ).fetch_all(pool).await?;

    Ok(result
        .into_iter()
        .filter_map(|it| it.email_address.map(QEDMailAddress::init_no_name).flatten())
        .collect::<Vec<QEDMailAddress>>())
}

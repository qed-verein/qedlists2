use super::mailinglist::*;
use eyre::Ok;
use sqlx::MySqlPool;

pub async fn query_mailinglist(
    pool: &MySqlPool,
    name: String,
) -> Result<QEDMailinglist, eyre::Error> {
    let result = sqlx::query!(
        "SELECT id, kind, title, sender_display_name, public_email_address FROM mailinglists WHERE title = ?",
        &name
    )
    .fetch_one(pool)
    .await?;

    let kind = Kind::try_from(result.kind)
        .map_err(|it| eyre::eyre!("Invalid mailinglist kind {} for mailinglist {}", it, name))?;
    let displayname = result
        .sender_display_name
        .ok_or(eyre::eyre!("Missing displayname for mailinglist {}", name))?;
    let email_address = result
        .public_email_address
        .ok_or(eyre::eyre!("Missing address for mailinglist {}", name))?;

    let address = QEDMailAddress::init(displayname, email_address).ok_or(eyre::eyre!(
        "Invalid email address for mailinglist {}",
        name
    ))?;

    let receivers = query_receivers(pool, result.id).await?;
    let senders = query_senders(pool, result.id).await?;

    Ok(QEDMailinglist {
        id: result.id,
        kind: kind,
        senders: AddressFilter::List(senders),
        receivers: receivers,
        address: address,
    })
}

async fn query_receivers(pool: &MySqlPool, id: i64) -> Result<Vec<QEDMailAddress>, eyre::Error> {
    let result = sqlx::query!(
        "SELECT email_address FROM all_subscriptions WHERE all_subscriptions.mailinglist_id = ? AND as_receiver = 1",
        id
    ).fetch_all(pool).await?;

    Ok(result
        .into_iter()
        .filter_map(|it| it.email_address.map(QEDMailAddress::init_no_name).flatten())
        .collect::<Vec<QEDMailAddress>>())
}
async fn query_senders(pool: &MySqlPool, id: i64) -> Result<Vec<QEDMailAddress>, eyre::Error> {
    let result = sqlx::query!(
        "SELECT email_address FROM all_subscriptions WHERE all_subscriptions.mailinglist_id = ? AND as_sender = 1",
        id
    ).fetch_all(pool).await?;

    Ok(result
        .into_iter()
        .filter_map(|it| it.email_address.map(QEDMailAddress::init_no_name).flatten())
        .collect::<Vec<QEDMailAddress>>())
}

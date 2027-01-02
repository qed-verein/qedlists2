//! Intended for e2e tests that don't directly come from spec
use super::common::*;

#[tokio::test]
async fn invalid_address_is_left_out_and_reported() {
    let t = token();
    let broken = format!("broken-{t}");
    let db = qeddb().await;
    create_list(
        &db,
        &t,
        "manual",
        "never",
        &[
            Subscription::new(address("alice", &t)).receiver(),
            Subscription::new(&broken).receiver(),
        ],
    )
    .await;
    let mut qedlists = Qedlists::start(&t, &[&t]);

    let subject = format!("With a broken receiver {t}");
    qedlists.deliver(&t, &Incoming::new("someone@example.org", &t, &subject));
    qedlists
        .wait_for_mail(&mailbox("alice"), &subject)
        .await
        .unwrap();
    qedlists
        .wait_for_mail(&qed_mailbox("webmaster"), &broken)
        .await
        .unwrap();
}

#[tokio::test]
async fn invalid_list_is_reported() {
    let t = token();
    let list = format!("{t}-participants");
    let db = qeddb().await;
    create_list(&db, &list, "participants", "never", &[]).await;
    let mut qedlists = Qedlists::start(&t, &[&list]);
    qedlists
        .wait_for_mail(&qed_mailbox("webmaster"), &list)
        .await
        .unwrap();
}

#[tokio::test]
async fn mails_can_be_sent_over_a_unix_socket() {
    let t = token();
    let db = qeddb().await;
    create_list(
        &db,
        &t,
        "manual",
        "never",
        &[Subscription::new(address("alice", &t)).receiver()],
    )
    .await;
    let mut qedlists = Qedlists::start_with(&t, &[&t], Smtp::UnixSocket);

    let subject = format!("Over the socket {t}");
    qedlists.deliver(&t, &Incoming::new("someone@example.org", &t, &subject));
    qedlists
        .wait_for_mail(&mailbox("alice"), &subject)
        .await
        .unwrap();
}

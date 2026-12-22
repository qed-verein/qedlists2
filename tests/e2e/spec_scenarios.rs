//! Put tests ensuring we follow the spec here.
use super::common::*;

fn obfuscated(address: &str) -> String {
    address.replace('@', " [at] ")
}

#[tokio::test]
async fn orgas_write_to_teilis_from_the_orgas_list() {
    let t = token();
    let teilis = format!("{t}-teilis");
    let orga = address("orga", &t);
    let teili = address("teili", &t);
    let db = qeddb().await;
    create_named_list(
        &db,
        &teilis,
        "participants",
        "unknown_senders",
        Some("Orgas Test"),
        &[
            Subscription::new(&orga).sender(),
            Subscription::new(&teili).receiver(),
            Subscription::new(address("mod", &t)).moderator(),
        ],
    )
    .await;
    let mut qedlists = Qedlists::start(&t, &[&teilis]);

    let subject = format!("Infos {t}");
    qedlists.deliver(&teilis, &Incoming::new(&orga, &teilis, &subject));
    let received = qedlists
        .wait_for_mail(&mailbox("teili"), &subject)
        .await
        .unwrap();
    assert_eq!(
        mailboxes(&received, Field::From),
        [(
            Some("Orgas Test".into()),
            format!("{t}-orgas@{LIST_DOMAIN}")
        )]
    );
    assert_eq!(mailboxes(&received, Field::ReplyTo), []);
    assert_eq!(header(&received, "X-Original-From"), Some(orga.clone()));

    let answer = format!("Answer {t}");
    qedlists.deliver(&teilis, &Incoming::new(&teili, &teilis, &answer));
    let hold = qedlists.list_folder(&teilis, "hold");
    qedlists.wait_for(&[hold], &answer).await.unwrap();
    qedlists.assert_no_mail("teili", &answer).await;
}

#[tokio::test]
async fn orgas_see_the_sender_and_reply_from_their_list() {
    let t = token();
    let ext = address("ext", &t);
    let orga1 = address("orga1", &t);
    let orga2 = address("orga2", &t);
    let db = qeddb().await;
    create_named_list(
        &db,
        &t,
        "organizers",
        "never",
        Some("Würzburg27"),
        &[
            Subscription::new(&orga1).receiver(),
            Subscription::new(&orga2).receiver(),
        ],
    )
    .await;
    let mut qedlists = Qedlists::start(&t, &[&t]);

    let question = format!("Question {t}");
    let mut mail = Incoming::new(&ext, &t, &question);
    mail.from = format!("Ext Person <{ext}>");
    qedlists.deliver(&t, &mail);
    let forwarded = qedlists
        .wait_for_mail(&mailbox("orga1"), &question)
        .await
        .unwrap();
    let from = mailboxes(&forwarded, Field::From);
    assert_eq!(
        from[0].0.as_deref(),
        Some(format!("Ext Person ({}) via Würzburg27", obfuscated(&ext)).as_str())
    );
    let reply_address = &from[0].1;
    assert!(
        reply_address.starts_with(&format!("{t}+")),
        "{reply_address}"
    );
    assert!(
        reply_address.ends_with(&format!("@{LIST_DOMAIN}")),
        "{reply_address}"
    );
    // With the ident, so "reply all" does not also write to the list.
    assert_eq!(
        mailboxes(&forwarded, Field::To),
        [(None, reply_address.clone())]
    );
    assert_eq!(mailboxes(&forwarded, Field::ReplyTo), []);

    let answer = format!("Answer {t}");
    let mut reply = Incoming::new(&orga1, &t, &answer);
    reply.delivered_to = reply_address.clone();
    qedlists.deliver(&t, &reply);
    let received = qedlists
        .wait_for_mail(&mailbox("ext"), &answer)
        .await
        .unwrap();
    assert_eq!(
        mailboxes(&received, Field::From),
        [(Some("Würzburg27".into()), format!("{t}@{LIST_DOMAIN}"))]
    );
    assert_eq!(mailboxes(&received, Field::To)[0].1, ext);
    qedlists
        .wait_for_mail(&mailbox("orga2"), &answer)
        .await
        .unwrap();
    qedlists.assert_no_mail("orga1", &answer).await;
}

#[tokio::test]
async fn austausch_shows_the_sender_and_replies_go_to_the_list() {
    let t = token();
    let teili1 = address("teili1", &t);
    let teili2 = address("teili2", &t);
    let db = qeddb().await;
    create_named_list(
        &db,
        &t,
        "exchange",
        "unknown_senders",
        Some("Würzburg27"),
        &[
            Subscription::new(&teili1).sender().receiver(),
            Subscription::new(&teili2).sender().receiver(),
        ],
    )
    .await;
    let mut qedlists = Qedlists::start(&t, &[&t]);

    let subject = format!("Mitfahrgelegenheit {t}");
    qedlists.deliver(&t, &Incoming::new(&teili1, &t, &subject));
    let received = qedlists
        .wait_for_mail(&mailbox("teili2"), &subject)
        .await
        .unwrap();
    let local_part = teili1.split('@').next().unwrap();
    assert_eq!(
        mailboxes(&received, Field::From),
        [(
            Some(format!(
                "{local_part} ({}) via Würzburg27",
                obfuscated(&teili1)
            )),
            format!("{t}@{LIST_DOMAIN}")
        )]
    );
    assert_eq!(mailboxes(&received, Field::ReplyTo), []);
}

#[tokio::test]
async fn legacy_lists_send_from_no_reply_with_reply_to_the_sender() {
    let t = token();
    legacy_list_sends_from_no_reply(&t, "bulletin", &t).await;
}

#[tokio::test]
async fn old_participant_lists_are_legacy_lists() {
    let t = token();
    legacy_list_sends_from_no_reply(&t, "participants_legacy", &format!("{t}-teilnehmer")).await;
}

async fn legacy_list_sends_from_no_reply(t: &str, kind: &str, list: &str) {
    let max = address("max", t);
    let db = qeddb().await;
    create_list(
        &db,
        list,
        kind,
        "never",
        &[Subscription::new(address("member", t)).receiver()],
    )
    .await;
    let mut qedlists = Qedlists::start(t, &[list]);

    let subject = format!("Newsletter {t}");
    let mut mail = Incoming::new(&max, list, &subject);
    mail.from = format!("Max Muster <{max}>");
    qedlists.deliver(list, &mail);
    let received = qedlists
        .wait_for_mail(&mailbox("member"), &subject)
        .await
        .unwrap();
    assert_eq!(
        mailboxes(&received, Field::From),
        [(
            Some(format!("Max Muster ({})", obfuscated(&max))),
            format!("no-reply@{DOMAIN}")
        )]
    );
    let reply_to: Vec<String> = mailboxes(&received, Field::ReplyTo)
        .into_iter()
        .map(|(_, address)| address)
        .collect();
    assert_eq!(reply_to, [max]);
}

#[tokio::test]
async fn vorstand_replies_from_the_function_address_to_reply_to() {
    let t = token();
    let ext = address("ext", &t);
    let other = address("other", &t);
    let v1 = address("v1", &t);
    let v2 = address("v2", &t);
    let db = qeddb().await;
    create_named_list(
        &db,
        &t,
        "function",
        "never",
        Some("QED-Vorstand"),
        &[
            Subscription::new(&v1).receiver(),
            Subscription::new(&v2).receiver(),
        ],
    )
    .await;
    let mut qedlists = Qedlists::start(&t, &[&t]);

    let question = format!("Mitgliedsbeitrag {t}");
    let mut mail = Incoming::new(&ext, &t, &question);
    mail.extra_headers = format!("Reply-To: {other}\n");
    qedlists.deliver(&t, &mail);
    let forwarded = qedlists
        .wait_for_mail(&mailbox("v1"), &question)
        .await
        .unwrap();
    let from = mailboxes(&forwarded, Field::From);
    let local_part = ext.split('@').next().unwrap();
    assert_eq!(
        from[0].0,
        Some(format!(
            "{local_part} ({} -> {}) via QED-Vorstand",
            obfuscated(&ext),
            obfuscated(&other)
        ))
    );
    let reply_address = &from[0].1;
    assert!(
        reply_address.starts_with(&format!("{t}+")),
        "{reply_address}"
    );
    assert!(
        reply_address.ends_with(&format!("@{DOMAIN}")),
        "{reply_address}"
    );
    assert_eq!(
        mailboxes(&forwarded, Field::To),
        [(None, reply_address.clone())]
    );
    // The `List-*` headers name the function address, not the internal one.
    let function_address = format!("{t}@{DOMAIN}");
    assert_eq!(
        header(&forwarded, "List-Post"),
        Some(format!("<mailto:{function_address}>"))
    );
    assert_eq!(
        header(&forwarded, "List-Help"),
        Some(format!(
            "<mailto:webmaster@{DOMAIN}?subject=Hilfe+zu+{}>",
            function_address.replace('@', "%40")
        ))
    );

    let answer = format!("Answer {t}");
    let mut reply = Incoming::new(&v1, &t, &answer);
    reply.delivered_to = reply_address.clone();
    qedlists.deliver(&t, &reply);
    let received = qedlists
        .wait_for_mail(&mailbox("other"), &answer)
        .await
        .unwrap();
    assert_eq!(
        mailboxes(&received, Field::From),
        [(Some("QED-Vorstand".into()), format!("{t}@{DOMAIN}"))]
    );
    // A reply looks like a personal mail, not like list mail.
    for name in ["List-Id", "List-Post", "List-Unsubscribe", "Precedence"] {
        assert_eq!(header(&received, name), None, "{name}");
    }
    qedlists
        .wait_for_mail(&mailbox("v2"), &answer)
        .await
        .unwrap();
    qedlists.assert_no_mail("ext", &answer).await;
    qedlists.assert_no_mail("v1", &answer).await;
}

#[tokio::test]
async fn forwards_carry_the_list_headers() {
    let t = token();
    let db = qeddb().await;
    let id = create_list(
        &db,
        &t,
        "manual",
        "never",
        &[Subscription::new(address("member", &t)).receiver()],
    )
    .await;
    let mut qedlists = Qedlists::start(&t, &[&t]);

    let subject = format!("Headers {t}");
    qedlists.deliver(&t, &Incoming::new("someone@example.org", &t, &subject));
    let received = qedlists
        .wait_for_mail(&mailbox("member"), &subject)
        .await
        .unwrap();
    let list = format!("{t}@{LIST_DOMAIN}");
    let encoded = format!("{t}%40{LIST_DOMAIN}");
    let owner = format!("webmaster@{DOMAIN}");
    let expected = [
        ("List-Owner", format!("<mailto:{owner}>")),
        (
            "List-Help",
            format!("<mailto:{owner}?subject=Hilfe+zu+{encoded}>"),
        ),
        (
            "List-Subscribe",
            format!("<mailto:{owner}?subject=Eintragen+in+{encoded}>"),
        ),
        (
            "List-Unsubscribe",
            format!("<mailto:{owner}?subject=Austragen+aus+{encoded}>"),
        ),
        (
            "List-Id",
            format!("{} <{id}.{LIST_DOMAIN}>", t.to_uppercase()),
        ),
        ("List-Post", format!("<mailto:{list}>")),
        ("Precedence", "list".into()),
        ("X-Auto-Response-Suppress", "All".into()),
    ];
    for (name, value) in expected {
        assert_eq!(header(&received, name), Some(value), "{name}");
    }
}

#[tokio::test]
async fn umlauts_survive() {
    let t = token();
    let juergen = address("juergen", &t);
    let db = qeddb().await;
    create_named_list(
        &db,
        &t,
        "exchange",
        "never",
        Some("Würzburg27"),
        &[Subscription::new(address("teili", &t)).receiver()],
    )
    .await;
    let mut qedlists = Qedlists::start(&t, &[&t]);

    // Encoded like a mail client would: RFC 2047 in headers, 8bit body.
    let mut mail = Incoming::new(&juergen, &t, &format!("=?UTF-8?Q?Gr=C3=BC=C3=9Fe_{t}?="));
    mail.from = format!("=?UTF-8?Q?J=C3=BCrgen_M=C3=BCller?= <{juergen}>");
    mail.extra_headers = "MIME-Version: 1.0\n\
                          Content-Type: text/plain; charset=utf-8\n\
                          Content-Transfer-Encoding: 8bit\n"
        .into();
    mail.body = "Größe und Maß\n".into();
    qedlists.deliver(&t, &mail);

    let received = qedlists.wait_for_mail(&mailbox("teili"), &t).await.unwrap();
    assert_eq!(subject(&received), Some(format!("Grüße {t}")));
    assert_eq!(
        body(&received).as_deref().map(str::trim),
        Some("Größe und Maß")
    );
    assert_eq!(
        mailboxes(&received, Field::From)[0].0,
        Some(format!(
            "Jürgen Müller ({}) via Würzburg27",
            obfuscated(&juergen)
        ))
    );
}

#[tokio::test]
async fn auto_replies_to_an_ident_are_rejected() {
    let t = token();
    let ext = address("ext", &t);
    let orga = address("orga", &t);
    let db = qeddb().await;
    create_list(
        &db,
        &t,
        "organizers",
        "never",
        &[Subscription::new(&orga).receiver()],
    )
    .await;
    let mut qedlists = Qedlists::start(&t, &[&t]);

    let question = format!("Question {t}");
    qedlists.deliver(&t, &Incoming::new(&ext, &t, &question));
    let forwarded = qedlists
        .wait_for_mail(&mailbox("orga"), &question)
        .await
        .unwrap();

    let away = format!("Abwesend {t}");
    let mut auto_reply = Incoming::new(&orga, &t, &away);
    auto_reply.delivered_to = from_address(&forwarded);
    auto_reply.extra_headers = "Auto-Submitted: auto-replied\n".into();
    qedlists.deliver(&t, &auto_reply);
    let rejected = qedlists.list_folder(&t, "rejected");
    qedlists.wait_for(&[rejected], &away).await.unwrap();
    // Rejected without sending anything, so this does not race.
    qedlists.assert_no_mail("ext", &away).await;
}

#[tokio::test]
async fn replies_by_others_are_held() {
    let t = token();
    let ext = address("ext", &t);
    let orga = address("orga", &t);
    let stranger = address("stranger", &t);
    let db = qeddb().await;
    create_list(
        &db,
        &t,
        "organizers",
        "never",
        &[
            Subscription::new(&orga).receiver(),
            Subscription::new(address("mod", &t)).moderator(),
        ],
    )
    .await;
    let mut qedlists = Qedlists::start(&t, &[&t]);
    let hold = qedlists.list_folder(&t, "hold");

    let question = format!("Question {t}");
    qedlists.deliver(&t, &Incoming::new(&ext, &t, &question));
    let forwarded = qedlists
        .wait_for_mail(&mailbox("orga"), &question)
        .await
        .unwrap();
    let reply_address = from_address(&forwarded);

    let by_stranger = format!("By a stranger {t}");
    let mut reply = Incoming::new(&stranger, &t, &by_stranger);
    reply.delivered_to = reply_address.clone();
    qedlists.deliver(&t, &reply);
    qedlists
        .wait_for(std::slice::from_ref(&hold), &by_stranger)
        .await
        .unwrap();
    // The notice names the sender, not the subject.
    qedlists
        .wait_for_mail(&mailbox("mod"), &stranger)
        .await
        .unwrap();

    let forged = format!("Forged {t}");
    let mut reply = Incoming::new(&orga, &t, &forged);
    reply.delivered_to = reply_address;
    reply.dmarc = "fail";
    qedlists.deliver(&t, &reply);
    qedlists
        .wait_for(std::slice::from_ref(&hold), &forged)
        .await
        .unwrap();

    // Held mails are moved to `hold` after the notice and never sent.
    qedlists.assert_no_mail("ext", &by_stranger).await;
    qedlists.assert_no_mail("ext", &forged).await;
}

#[tokio::test]
async fn unmoderated_list_forwards_unauthenticated_mail_and_spam() {
    let t = token();
    let db = qeddb().await;
    create_list(
        &db,
        &t,
        "manual",
        "never",
        &[
            Subscription::new(address("alice", &t)).receiver(),
            Subscription::new(address("bob", &t)).receiver(),
        ],
    )
    .await;
    let mut qedlists = Qedlists::start(&t, &[&t]);

    let subject = format!("Unmoderated {t}");
    let mut mail = Incoming::new("someone@example.org", &t, &subject);
    mail.dmarc = "fail";
    qedlists.deliver(&t, &mail);

    qedlists
        .wait_for_mail(&mailbox("alice"), &subject)
        .await
        .unwrap();
    qedlists
        .wait_for_mail(&mailbox("bob"), &subject)
        .await
        .unwrap();
    let cur = qedlists.list_folder(&t, "cur");
    qedlists.wait_for(&[cur], &subject).await.unwrap();

    let spam = format!("Spam {t}");
    let mut mail = Incoming::new("someone@example.org", &t, &spam);
    mail.extra_headers = "X-Spam: Yes\n".into();
    qedlists.deliver(&t, &mail);
    qedlists
        .wait_for_mail(&mailbox("alice"), &spam)
        .await
        .unwrap();
}

#[tokio::test]
async fn moderated_list_holds_what_it_does_not_accept() {
    let t = token();
    let db = qeddb().await;
    create_list(
        &db,
        &t,
        "exchange",
        "unknown_senders",
        &[
            Subscription::new(address("alice", &t)).sender().receiver(),
            Subscription::new(address("mod", &t)).moderator(),
        ],
    )
    .await;
    let mut qedlists = Qedlists::start(&t, &[&t]);
    let alice = address("alice", &t);
    let hold = qedlists.list_folder(&t, "hold");

    let accepted = format!("Accepted {t}");
    qedlists.deliver(&t, &Incoming::new(&alice, &t, &accepted));
    qedlists
        .wait_for_mail(&mailbox("alice"), &accepted)
        .await
        .unwrap();

    let forged = format!("Forged {t}");
    let mut mail = Incoming::new(&alice, &t, &forged);
    mail.dmarc = "fail";
    qedlists.deliver(&t, &mail);
    qedlists
        .wait_for(std::slice::from_ref(&hold), &forged)
        .await
        .unwrap();

    let spam = format!("Spam {t}");
    let mut mail = Incoming::new(&alice, &t, &spam);
    mail.extra_headers = "X-Spam: Yes\n".into();
    qedlists.deliver(&t, &mail);
    qedlists
        .wait_for(std::slice::from_ref(&hold), &spam)
        .await
        .unwrap();

    let stranger = address("stranger", &t);
    let unknown = format!("Unknown {t}");
    qedlists.deliver(&t, &Incoming::new(&stranger, &t, &unknown));
    qedlists
        .wait_for(std::slice::from_ref(&hold), &unknown)
        .await
        .unwrap();
    qedlists
        .wait_for_mail(&mailbox("mod"), &stranger)
        .await
        .unwrap();

    for subject in [&forged, &spam, &unknown] {
        qedlists.assert_no_mail("alice", subject).await;
    }
}

#[tokio::test]
async fn bounce_keeps_the_empty_envelope_sender() {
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
    let mut qedlists = Qedlists::start(&t, &[&t]);

    let subject = format!("Undelivered Mail Returned to Sender {t}");
    let mut bounce = Incoming::new("MAILER-DAEMON@example.org", &t, &subject);
    bounce.return_path = String::new();
    bounce.dmarc = "none";
    bounce.extra_headers = "Auto-Submitted: auto-replied\n".into();
    qedlists.deliver(&t, &bounce);

    let received = qedlists
        .wait_for_mail(&mailbox("alice"), &subject)
        .await
        .unwrap();
    assert!(
        received
            .lines()
            .any(|line| line.trim_end() == "Return-Path: <>"),
        "{received}"
    );
}
#[tokio::test]
async fn always_moderated_list_holds_even_allowed_senders() {
    let t = token();
    let alice = address("alice", &t);
    let db = qeddb().await;
    create_list(
        &db,
        &t,
        "exchange",
        "always",
        &[
            Subscription::new(&alice).sender().receiver(),
            Subscription::new(address("mod", &t)).moderator(),
        ],
    )
    .await;
    let mut qedlists = Qedlists::start(&t, &[&t]);

    let subject = format!("Allowed but moderated {t}");
    qedlists.deliver(&t, &Incoming::new(&alice, &t, &subject));
    let hold = qedlists.list_folder(&t, "hold");
    qedlists.wait_for(&[hold], &subject).await.unwrap();
    // The notice names the sender, not the subject.
    qedlists
        .wait_for_mail(&mailbox("mod"), &alice)
        .await
        .unwrap();
    qedlists.assert_no_mail("alice", &subject).await;
}

#[tokio::test]
async fn mail_that_already_passed_the_list_is_rejected() {
    let t = token();
    let db = qeddb().await;
    let id = create_list(
        &db,
        &t,
        "manual",
        "never",
        &[Subscription::new(address("alice", &t)).receiver()],
    )
    .await;
    let mut qedlists = Qedlists::start(&t, &[&t]);

    let subject = format!("Loop {t}");
    let mut mail = Incoming::new("someone@example.org", &t, &subject);
    mail.extra_headers = format!("X-Qedlists-List: {id}.{LIST_DOMAIN}\n");
    qedlists.deliver(&t, &mail);
    let rejected = qedlists.list_folder(&t, "rejected");
    qedlists.wait_for(&[rejected], &subject).await.unwrap();
    // Rejected without sending anything, so this does not race.
    qedlists.assert_no_mail("alice", &subject).await;
}

#[tokio::test]
async fn mail_with_two_from_headers_is_rejected() {
    let t = token();
    let alice = address("alice", &t);
    let db = qeddb().await;
    create_list(
        &db,
        &t,
        "exchange",
        "unknown_senders",
        &[Subscription::new(&alice).sender().receiver()],
    )
    .await;
    let mut qedlists = Qedlists::start(&t, &[&t]);

    // rspamd and we might read different ones, so this is rejected
    let subject = format!("Two From {t}");
    let mut mail = Incoming::new("me@attacker.example.org", &t, &subject);
    mail.extra_headers = format!("From: {alice}\n");
    qedlists.deliver(&t, &mail);
    let rejected = qedlists.list_folder(&t, "rejected");
    qedlists.wait_for(&[rejected], &subject).await.unwrap();
    qedlists.assert_no_mail("alice", &subject).await;
}

#[tokio::test]
async fn reply_goes_to_from_if_reply_to_has_several_addresses() {
    let t = token();
    let ext = address("ext", &t);
    let orga = address("orga", &t);
    let db = qeddb().await;
    create_list(
        &db,
        &t,
        "organizers",
        "never",
        &[Subscription::new(&orga).receiver()],
    )
    .await;
    let mut qedlists = Qedlists::start(&t, &[&t]);

    let question = format!("Question {t}");
    let mut mail = Incoming::new(&ext, &t, &question);
    mail.extra_headers = format!(
        "Reply-To: {}, {}\n",
        address("first", &t),
        address("second", &t)
    );
    qedlists.deliver(&t, &mail);
    let forwarded = qedlists
        .wait_for_mail(&mailbox("orga"), &question)
        .await
        .unwrap();

    let answer = format!("Answer {t}");
    let mut reply = Incoming::new(&orga, &t, &answer);
    reply.delivered_to = from_address(&forwarded);
    qedlists.deliver(&t, &reply);
    qedlists
        .wait_for_mail(&mailbox("ext"), &answer)
        .await
        .unwrap();
    qedlists.assert_no_mail("first", &answer).await;
    qedlists.assert_no_mail("second", &answer).await;
}

#[tokio::test]
async fn lists_created_while_running_are_picked_up() {
    let t = token();
    let mut qedlists = Qedlists::start(&t, &[]);
    let db = qeddb().await;
    create_list(
        &db,
        &t,
        "manual",
        "never",
        &[Subscription::new(address("alice", &t)).receiver()],
    )
    .await;
    qedlists.add_mailbox(&t);

    let subject = format!("New list {t}");
    qedlists.deliver(&t, &Incoming::new("someone@example.org", &t, &subject));
    qedlists
        .wait_for_mail(&mailbox("alice"), &subject)
        .await
        .unwrap();
}

// Rejected mails are not reported to the webmaster yet (see the todo in the
// handler), so these tests are expected to fail at waiting for the
// notification. Once it exists, they fail with "did not panic": then remove
// `should_panic`.

#[tokio::test]
#[should_panic(expected = "/webmaster/new")]
async fn ident_on_a_list_without_replies_is_rejected_and_reported() {
    let t = token();
    let teili = address("teili", &t);
    let db = qeddb().await;
    create_list(
        &db,
        &t,
        "exchange",
        "never",
        &[Subscription::new(&teili).sender().receiver()],
    )
    .await;
    let mut qedlists = Qedlists::start(&t, &[&t]);

    let subject = format!("Ident without replies {t}");
    let mut mail = Incoming::new(&teili, &t, &subject);
    mail.delivered_to = format!("{t}+abcdefghijkl@{LIST_DOMAIN}");
    qedlists.deliver(&t, &mail);
    let rejected = qedlists.list_folder(&t, "rejected");
    qedlists.wait_for(&[rejected], &subject).await.unwrap();
    qedlists
        .wait_for_mail(&qed_mailbox("webmaster"), &t)
        .await
        .unwrap();
}

#[tokio::test]
#[should_panic(expected = "/webmaster/new")]
async fn unknown_ident_is_rejected_and_reported() {
    let t = token();
    let orga = address("orga", &t);
    let db = qeddb().await;
    create_list(
        &db,
        &t,
        "organizers",
        "never",
        &[Subscription::new(&orga).receiver()],
    )
    .await;
    let mut qedlists = Qedlists::start(&t, &[&t]);

    // From a receiver, so it is not held as a reply by someone else first.
    let subject = format!("Unknown ident {t}");
    let mut mail = Incoming::new(&orga, &t, &subject);
    mail.delivered_to = format!("{t}+abcdefghijkl@{LIST_DOMAIN}");
    qedlists.deliver(&t, &mail);
    let rejected = qedlists.list_folder(&t, "rejected");
    qedlists.wait_for(&[rejected], &subject).await.unwrap();
    qedlists
        .wait_for_mail(&qed_mailbox("webmaster"), &t)
        .await
        .unwrap();
}

#[tokio::test]
#[should_panic(expected = "/webmaster/new")]
async fn ident_of_another_list_is_rejected_and_reported() {
    let t = token();
    let a = format!("{t}-a");
    let b = format!("{t}-b");
    let ext = address("ext", &t);
    let orga = address("orga", &t);
    let db = qeddb().await;
    for list in [&a, &b] {
        create_list(
            &db,
            list,
            "organizers",
            "never",
            &[Subscription::new(&orga).receiver()],
        )
        .await;
    }
    let mut qedlists = Qedlists::start(&t, &[&a, &b]);

    let question = format!("Question {t}");
    qedlists.deliver(&a, &Incoming::new(&ext, &a, &question));
    let forwarded = qedlists
        .wait_for_mail(&mailbox("orga"), &question)
        .await
        .unwrap();
    let reply_address = from_address(&forwarded);
    let ident = reply_address
        .split_once('+')
        .and_then(|(_, rest)| rest.split_once('@'))
        .map(|(ident, _)| ident.to_string())
        .unwrap();

    let answer = format!("Answer via the wrong list {t}");
    let mut reply = Incoming::new(&orga, &b, &answer);
    reply.delivered_to = format!("{b}+{ident}@{LIST_DOMAIN}");
    qedlists.deliver(&b, &reply);
    let rejected = qedlists.list_folder(&b, "rejected");
    qedlists.wait_for(&[rejected], &answer).await.unwrap();
    qedlists.assert_no_mail("ext", &answer).await;
    qedlists
        .wait_for_mail(&qed_mailbox("webmaster"), &t)
        .await
        .unwrap();
}

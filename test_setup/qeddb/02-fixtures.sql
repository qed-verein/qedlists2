-- A few lists for trying things by hand with sendmail.sh. The end-to-end tests
-- create their own lists and do not rely on these.

INSERT INTO mailinglists (id, kind, moderation_state, title, sender_display_name) VALUES
    (1, 'organizers', 'unknown_senders', 'test27-orgas', 'Orgas Test 2027'),
    (2, 'participants', 'always', 'test27-teilis', NULL),
    (3, 'manual', 'never', 'test-info', NULL);

INSERT INTO all_subscriptions (mailinglist_id, email_address, as_sender, as_receiver, as_moderator) VALUES
    (1, 'foo@qed-verein.de', TRUE, TRUE, FALSE),
    (1, 'bar@qed-verein.de', FALSE, TRUE, FALSE),
    (1, 'webmaster@qed-verein.de', FALSE, FALSE, TRUE),
    (2, 'foo@qed-verein.de', FALSE, TRUE, FALSE),
    (2, 'bar@qed-verein.de', FALSE, TRUE, FALSE),
    (2, 'webmaster@qed-verein.de', FALSE, FALSE, TRUE),
    (3, 'foo@qed-verein.de', FALSE, TRUE, FALSE),
    (3, 'bar@qed-verein.de', FALSE, TRUE, FALSE);

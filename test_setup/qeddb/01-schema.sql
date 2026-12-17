-- Only the relevant parts of qeddb
-- We want to keep the types aligned with QEDDB such that `cargo sqlx prepare`
-- against the test db produces the same results as against qeddb

CREATE TABLE mailinglists (
    id BIGINT NOT NULL AUTO_INCREMENT PRIMARY KEY,
    kind ENUM('manual', 'function', 'organizers', 'participants', 'exchange', 'bulletin', 'participants_legacy') NOT NULL,
    moderation_state ENUM('never', 'always', 'unknown_senders') NOT NULL,
    title VARCHAR(255) NULL,
    sender_display_name VARCHAR(255) NULL
) DEFAULT CHARSET = utf8mb4 COLLATE = utf8mb4_general_ci;

CREATE TABLE all_subscriptions (
    mailinglist_id BIGINT NOT NULL,
    email_address VARCHAR(255) NULL,
    as_sender BOOLEAN NOT NULL DEFAULT FALSE,
    as_receiver BOOLEAN NOT NULL DEFAULT FALSE,
    as_moderator BOOLEAN NOT NULL DEFAULT FALSE
) DEFAULT CHARSET = utf8mb4 COLLATE = utf8mb4_general_ci;

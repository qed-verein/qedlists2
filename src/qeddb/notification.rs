use crate::notify::{Notification, NotificationTexts};

const PREFIX: &str = "[QED-Lists]";
#[derive(Debug, Clone, Copy, Default)]
pub struct QedNotificationTexts;

impl NotificationTexts for QedNotificationTexts {
    fn subject(&self, notification: &Notification) -> String {
        let tail = match notification {
            Notification::InvalidAddress { .. } => "Ungültige Adresse in einer Mailingliste",
            Notification::SkippedRecipients { .. } => "Mail nicht an alle Empfänger:innen gesendet",
            Notification::RefusedRecipients { .. } => "Mail nicht an alle Empfänger:innen gesendet",
            Notification::GaveUp { .. } => "Mail konnte nicht verarbeitet werden",
            Notification::InvalidList { .. } => "Mailingliste kann nicht geladen werden",
        };
        format!("{PREFIX} {tail}")
    }

    fn body(&self, notification: &Notification) -> String {
        match notification {
            Notification::InvalidAddress {
                list,
                address,
                reason,
            } => format!(
                "Das Senden an die Adresse {address:?} auf der Mailingliste {list} schlägt fehl: {reason}.\n\nBis sie in der QED-DB korrigiert ist, wird sie in allen Listen ausgelassen."
            ),
            Notification::SkippedRecipients { mail, recipients } => {
                let recipients: Vec<String> = recipients.iter().map(ToString::to_string).collect();
                format!(
                    "Die Mail {mail:?} wurde nicht an die folgenden Empfänger:innen gesendet, weil ihre Adressen ungültig sind: {}",
                    recipients.join(", ")
                )
            }
            Notification::RefusedRecipients { mail, recipients } => {
                let recipients: Vec<String> = recipients
                    .iter()
                    .map(|(address, reply)| format!("- {address}: {reply}"))
                    .collect();
                format!(
                    "Der Mailserver hat die Mail {mail:?} für die folgenden Empfänger:innen abgelehnt:\n\n{}",
                    recipients.join("\n")
                )
            }
            Notification::GaveUp { mail, reason } => format!(
                "Die Mail {mail:?} konnte nicht verarbeitet werden und wurde nach failed/ verschoben: {reason}\n\n\
                 Sobald das Problem behoben ist, kann sie für einen neuen Versuch zurück nach new/ verschoben werden."
            ),
            Notification::InvalidList { mailbox, reason } => format!(
                "Die Mailingliste {mailbox} kann nicht geladen werden: {reason}\n\n\
                 Bis sie in der QED-DB korrigiert ist, werden ihre Mails nicht verarbeitet."
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::interface::MailAddress;

    /// One of each kind. The match makes a new kind fail to compile here
    /// until it is added.
    fn examples() -> Vec<Notification> {
        let all = vec![
            Notification::InvalidAddress {
                list: "liste@lists.qed-verein.de".into(),
                address: "a b@example.org".into(),
                reason: "invalid".into(),
            },
            Notification::SkippedRecipients {
                mail: "new/1".into(),
                recipients: vec![MailAddress::new("a@example.org").unwrap()],
            },
            Notification::RefusedRecipients {
                mail: "cur/1".into(),
                recipients: vec![(
                    MailAddress::new("a@example.org").unwrap(),
                    "permanent error (550): no such user".into(),
                )],
            },
            Notification::GaveUp {
                mail: "new/1".into(),
                reason: "SMTP error".into(),
            },
            Notification::InvalidList {
                mailbox: "liste".into(),
                reason: "unknown kind".into(),
            },
        ];
        for notification in &all {
            match notification {
                Notification::InvalidAddress { .. }
                | Notification::SkippedRecipients { .. }
                | Notification::RefusedRecipients { .. }
                | Notification::GaveUp { .. }
                | Notification::InvalidList { .. } => {}
            }
        }
        all
    }

    /// Catches indentation of the source code that ends up in the text,
    /// e.g. from a string literal continued on the next line without `\`.
    #[test]
    fn texts_have_no_stray_whitespace() {
        let texts = QedNotificationTexts;
        for notification in examples() {
            let subject = texts.subject(&notification);
            let body = texts.body(&notification);
            for line in subject.lines().chain(body.lines()) {
                assert_eq!(line, line.trim(), "{notification:?}: {line:?}");
                assert!(!line.contains("  "), "{notification:?}: {line:?}");
            }
        }
    }
}

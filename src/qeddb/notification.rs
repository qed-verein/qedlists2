use crate::notify::{Notification, NotificationTexts};

const PREFIX: &str = "[QED-Lists]";
#[derive(Debug, Clone, Copy, Default)]
pub struct QedNotificationTexts;

impl NotificationTexts for QedNotificationTexts {
    fn subject(&self, notification: &Notification) -> String {
        let tail = match notification {
            Notification::InvalidAddress { .. } => "Ungültige Adresse in einer Mailingliste",
            Notification::SkippedRecipients { .. } => "Mail nicht an alle Empfänger:innen gesendet",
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
                "Das Senden an die Adresse {address:?} auf der Mailingliste {list} schlägt fehl: {reason}. \n\nBis sie in der QED-DB korrigiert ist, wird sie in allen Listen ausgelassen."
            ),
            Notification::SkippedRecipients { mail, recipients } => {
                let recipients: Vec<String> = recipients.iter().map(ToString::to_string).collect();
                format!(
                    "Die Mail {mail:?} wurde nicht an die folgenden Empfänger:innen gesendet, weil ihre Adressen ungültig sind: {}",
                    recipients.join(", ")
                )
            }
            Notification::GaveUp { mail, reason } => format!(
                "Die Mail {mail:?} konnte nicht verarbeitet werden und wurde nach failed/ verschoben: {reason}\n\n\
                 Sobald das Problem behoben ist, kann sie für einen neuen Versuch zurück nach new/ verschoben werden."
            ),
            Notification::InvalidList { mailbox, reason } => format!(
                "Die Mailingliste {mailbox} kann nicht geladen werden: {reason}

                 Bis sie in der QED-DB korrigiert ist, werden ihre Mails nicht verarbeitet."
            ),
        }
    }
}

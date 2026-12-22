//! Headers of our own. We write them into the mails we send and read them
//! back when such a mail comes in again.

/// Marks mails we already forwarded for a list, to detect loops. The value
/// is [`crate::logic::list_marker`].
pub const LIST_MARKER_HEADER: &str = "X-Qedlists-List";

/// Marks mails we wrote ourselves (moderation requests and other
/// notifications), see [`crate::incoming::is_control_mail`].
pub const CONTROL_HEADER: &str = "X-Qedlists-Control";

use crate::headers::{CONTROL_HEADER, LIST_MARKER_HEADER};
use crate::interface::MailAddress;
use crate::logic::Forward;
use lettre::address::Address;
use lettre::message::header::{self, Header, HeaderName, HeaderValue, Headers};
use lettre::message::{Mailbox, Mailboxes};

#[derive(Debug, thiserror::Error)]
pub enum RewriteError {
    #[error("Invalid address: {0}")]
    Address(#[from] lettre::address::AddressError),
    #[error("Invalid header name: {0}")]
    HeaderName(#[from] header::InvalidHeaderName),
}

pub struct ListInfo {
    /// The address the list is known by ([`crate::interface::Mailinglist::public_address`]).
    pub address: MailAddress,
    pub owner: MailAddress,
    /// See [`crate::logic::list_marker`].
    pub marker: String,
    /// See [`crate::interface::Mailinglist::request_subject`].
    pub help_subject: String,
    pub subscribe_subject: String,
    pub unsubscribe_subject: String,
}

/// Headers of the original that are replaced or have to go because we change the mail.
fn is_dropped(name: &str) -> bool {
    matches!(
        name,
        "from"
            | "to"
            | "cc"
            | "bcc"
            | "reply-to"
            | "sender"
            | "return-path"
            | "delivered-to"
            | "x-original-to"
            | "x-original-from"
            | "dkim-signature"
            | "domainkey-signature"
            | "precedence"
            | "x-auto-response-suppress"
    ) || name.starts_with("list-")
        || name.eq_ignore_ascii_case(CONTROL_HEADER)
        || is_check_result(name)
}

/// Results of the checks on the original. Another of our lists must not read
/// them as its own, and ARC is broken by our changes anyway.
fn is_check_result(name: &str) -> bool {
    name == "authentication-results"
        || name == "x-spam"
        || ["arc-", "x-spam-", "x-rspamd-"]
            .iter()
            .any(|prefix| name.starts_with(prefix))
}

pub fn to_address(address: &MailAddress) -> Result<Address, RewriteError> {
    Ok(address.address().parse()?)
}

pub fn to_mailbox(address: &MailAddress) -> Result<Mailbox, RewriteError> {
    Ok(Mailbox::new(
        address.display_name().map(str::to_string),
        to_address(address)?,
    ))
}

fn to_mailboxes(addresses: &[MailAddress]) -> Result<Mailboxes, RewriteError> {
    addresses
        .iter()
        .map(to_mailbox)
        .collect::<Result<Vec<_>, _>>()
        .map(Mailboxes::from_iter)
}

/// Percent-encodes text for the query of a `mailto:` URL.
fn mailto_encode(text: &str) -> String {
    text.bytes()
        .map(|byte| match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                (byte as char).to_string()
            }
            b' ' => "+".to_string(),
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

/// The headers we add to a forwarded mail.
fn new_headers(list: &ListInfo, forward: &Forward) -> Result<Headers, RewriteError> {
    let mut headers = Headers::new();
    headers.set(header::From::from(to_mailboxes(std::slice::from_ref(
        &forward.from,
    ))?));
    if !forward.to.is_empty() {
        headers.set(header::To::from(to_mailboxes(&forward.to)?));
    }
    if !forward.reply_to.is_empty() {
        headers.set(header::ReplyTo::from(to_mailboxes(&forward.reply_to)?));
    }
    headers.set(XOriginalFrom(to_mailbox(&forward.x_original_from)?));

    let mut raw = |name: &str, value: String| -> Result<(), RewriteError> {
        headers.insert_raw(HeaderValue::new(
            HeaderName::new_from_ascii(name.to_string())?,
            value,
        ));
        Ok(())
    };
    raw(LIST_MARKER_HEADER, list.marker.clone())?;
    // Anyone can set it, so it is only passed on for our own mails.
    if forward.control {
        raw(CONTROL_HEADER, "yes".into())?;
    }
    // Replies should look like personal mails, see `Forward::reply`.
    if !forward.reply {
        let list_address = list.address.address();
        let owner = list.owner.address();
        let to_owner =
            |subject: &str| format!("<mailto:{owner}?subject={}>", mailto_encode(subject));
        raw("List-Owner", format!("<mailto:{owner}>"))?;
        raw("List-Help", to_owner(&list.help_subject))?;
        raw("List-Subscribe", to_owner(&list.subscribe_subject))?;
        raw("List-Unsubscribe", to_owner(&list.unsubscribe_subject))?;
        raw(
            "List-Id",
            format!(
                "{} <{}>",
                list.address.local_part().to_uppercase(),
                list.marker
            ),
        )?;
        raw("List-Post", format!("<mailto:{list_address}>"))?;
        raw("Precedence", "list".into())?;
        raw("X-Auto-Response-Suppress", "All".into())?;
    }
    Ok(headers)
}

/// The `X-Original-From` header, encoded like `From` so it can be read as an
/// address. Our mail library encodes headers it does not know as free text,
/// which breaks quoted display names with non-ASCII characters (the encoded
/// words swallow the quotes).
#[derive(Debug, Clone)]
struct XOriginalFrom(Mailbox);

impl Header for XOriginalFrom {
    fn name() -> HeaderName {
        HeaderName::new_from_ascii_str("X-Original-From")
    }

    fn parse(s: &str) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        Ok(Self(s.parse()?))
    }

    fn display(&self) -> HeaderValue {
        // The library keeps its address encoder private, so this borrows the
        // one of `Sender`, another single address header.
        let mut headers = Headers::new();
        headers.set(header::Sender::from(self.0.clone()));
        let rendered = headers.to_string();
        // A header name cannot contain a colon, so this splits off `Sender`.
        let encoded = rendered
            .split_once(':')
            .map_or("", |(_, value)| value)
            .trim_start_matches(' ')
            .trim_end_matches("\r\n");
        // Encoded above, which is what makes this "dangerous" call safe.
        HeaderValue::dangerous_new_pre_encoded(Self::name(), self.0.to_string(), encoded.into())
    }
}

/// Splits a raw mail into the header lines and the body (starting after the empty line).
fn split_mail(raw: &[u8]) -> (&[u8], &[u8]) {
    let mut start = 0;
    while start < raw.len() {
        let end = raw[start..]
            .iter()
            .position(|&b| b == b'\n')
            .map_or(raw.len(), |p| start + p + 1);
        let line = &raw[start..end];
        if line == b"\n" || line == b"\r\n" {
            return (&raw[..start], &raw[end..]);
        }
        start = end;
    }
    (raw, &[])
}

/// Splits header lines into complete headers (including folded continuation lines).
fn split_headers(block: &[u8]) -> Vec<&[u8]> {
    let mut headers: Vec<&[u8]> = vec![];
    let mut header_start = 0;
    let mut line_start = 0;
    while line_start < block.len() {
        let line_end = block[line_start..]
            .iter()
            .position(|&b| b == b'\n')
            .map_or(block.len(), |p| line_start + p + 1);
        let continues = matches!(block[line_start], b' ' | b'\t');
        if !continues && line_start > header_start {
            headers.push(&block[header_start..line_start]);
            header_start = line_start;
        }
        line_start = line_end;
    }
    if header_start < block.len() {
        headers.push(&block[header_start..]);
    }
    headers
}

fn header_name(header: &[u8]) -> String {
    let end = header
        .iter()
        .position(|&b| b == b':')
        .unwrap_or(header.len());
    String::from_utf8_lossy(&header[..end])
        .trim()
        .to_ascii_lowercase()
}

fn push_crlf(out: &mut Vec<u8>, data: &[u8]) {
    let mut previous = 0;
    for &byte in data {
        if byte == b'\n' && previous != b'\r' {
            out.push(b'\r');
        }
        out.push(byte);
        previous = byte;
    }
}

/// Builds the mail to send: the original with new addressing and `List-*`
/// headers. Everything else (body, encoding, other headers) is kept as is.
pub fn rewrite(raw: &[u8], list: &ListInfo, forward: &Forward) -> Result<Vec<u8>, RewriteError> {
    let (header_block, body) = split_mail(raw);
    let mut out = vec![];
    for header in split_headers(header_block) {
        if !is_dropped(&header_name(header)) {
            push_crlf(&mut out, header);
            if !out.ends_with(b"\n") {
                out.extend_from_slice(b"\r\n");
            }
        }
    }
    out.extend_from_slice(new_headers(list, forward)?.to_string().as_bytes());
    out.extend_from_slice(b"\r\n");
    push_crlf(&mut out, body);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::idents::ident::Ident;
    use mail_parser::MessageParser;

    fn addr(name: Option<&str>, address: &str) -> MailAddress {
        MailAddress::new(address)
            .unwrap()
            .set_display_name(name.map(str::to_string))
    }

    fn list() -> ListInfo {
        ListInfo {
            address: addr(None, "wuerzburg27@lists.qed-verein.de"),
            owner: addr(None, "webmaster@qed-verein.de"),
            marker: "id-wuerzburg27.lists.qed-verein.de".into(),
            help_subject: "Hilfe zu wuerzburg27@lists.qed-verein.de".into(),
            subscribe_subject: "Eintragen in wuerzburg27@lists.qed-verein.de".into(),
            unsubscribe_subject: "Austragen aus wuerzburg27@lists.qed-verein.de".into(),
        }
    }

    fn forward() -> Forward {
        Forward {
            from: addr(
                Some("Jörg via Würzburg27"),
                "wuerzburg27@lists.qed-verein.de",
            )
            .with_ident(&Ident::new("abc123")),
            to: vec![addr(None, "wuerzburg27@lists.qed-verein.de")],
            recipients: vec![
                addr(None, "secret-a@qed-verein.de"),
                addr(None, "secret-b@qed-verein.de"),
            ],
            reply_to: vec![addr(Some("Re Ply"), "reply@example.org")],
            x_original_from: addr(Some("Jörg"), "joerg@example.org"),
            remember: None,
            null_sender: false,
            reply: false,
            control: false,
        }
    }

    const MAIL: &[u8] = b"Return-Path: <joerg@example.org>\n\
Delivered-To: wuerzburg27@lists.qed-verein.de\n\
DKIM-Signature: v=1; a=rsa-sha256;\n\tb=abc\n\
From: Joerg <joerg@example.org>\n\
To: wuerzburg27@lists.qed-verein.de\n\
Subject: =?UTF-8?Q?Gr=C3=BC=C3=9Fe?=\n\
List-Id: old\n\
Message-ID: <1@example.org>\n\
\n\
Hallo\nWelt\n.\n";

    #[test]
    fn rewrites_headers_and_keeps_the_rest() {
        let out = rewrite(MAIL, &list(), &forward()).unwrap();
        let text = String::from_utf8(out.clone()).unwrap();
        assert!(
            !text.replace("\r\n", "").contains('\n'),
            "only CRLF: {text:?}"
        );
        assert!(text.ends_with("\r\n\r\nHallo\r\nWelt\r\n.\r\n"), "{text:?}");

        let message = MessageParser::new().parse(&out).unwrap();
        let headers = message.headers();
        assert_eq!(headers.subject(), Some("Grüße"));
        assert_eq!(headers.message_id(), Some("1@example.org"));
        assert!(headers.get("Return-Path").is_none());
        assert!(headers.get("Delivered-To").is_none());
        assert!(headers.get("DKIM-Signature").is_none());
        assert_eq!(headers.all("List-Id").count(), 1);

        let from = headers.from().unwrap().first().unwrap();
        assert_eq!(from.name(), Some("Jörg via Würzburg27"));
        assert_eq!(
            from.address(),
            Some("wuerzburg27+abc123@lists.qed-verein.de")
        );
        let to: Vec<_> = headers
            .to()
            .unwrap()
            .mailboxes()
            .filter_map(|m| m.address().map(str::to_string))
            .collect();
        assert_eq!(to, ["wuerzburg27@lists.qed-verein.de"]);
        let reply_to = headers.reply_to().unwrap().first().unwrap();
        assert_eq!(reply_to.address(), Some("reply@example.org"));
        assert!(!text.contains("secret-"), "receivers leaked: {text:?}");

        let original_from = headers.get("X-Original-From").unwrap();
        assert!(String::from_utf8_lossy(original_from.raw_value()).contains("joerg@example.org"));
        assert_eq!(headers.all("X-Original-From").count(), 1);
        assert!(
            text.contains("List-Id: WUERZBURG27 <id-wuerzburg27.lists.qed-verein.de>\r\n"),
            "{text:?}"
        );
        assert!(text.contains("List-Unsubscribe: <mailto:webmaster@qed-verein.de?subject=Austragen+aus+wuerzburg27%40lists.qed-verein.de>\r\n"), "{text:?}");
        assert!(text.contains("List-Post: <mailto:wuerzburg27@lists.qed-verein.de>\r\n"));
        assert!(text.contains("Precedence: list\r\n"));
        assert!(text.contains("X-Auto-Response-Suppress: All\r\n"));
        assert!(text.contains("X-Russell-List: id-wuerzburg27.lists.qed-verein.de\r\n"));
    }

    #[test]
    fn replies_look_like_personal_mails() {
        let mut forward = forward();
        forward.reply = true;
        let out = rewrite(MAIL, &list(), &forward).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(!text.to_ascii_lowercase().contains("\nlist-"), "{text:?}");
        assert!(!text.contains("Precedence"), "{text:?}");
        assert!(text.contains("X-Russell-List: id-wuerzburg27.lists.qed-verein.de\r\n"));
        // Auto-replies to a reply, e.g. an out of office, are wanted.
        assert!(!text.contains("X-Auto-Response-Suppress"), "{text:?}");
        assert_eq!(text.matches("X-Original-From:").count(), 1);
    }

    #[test]
    fn names_with_special_characters_survive() {
        let mut forward = forward();
        let name = "Max \"Mx\" Muster (max [at] example.org) via QED-Vorstand, Test";
        forward.from = forward.from.set_display_name(Some(name.into()));
        let out = rewrite(MAIL, &list(), &forward).unwrap();
        let message = MessageParser::new().parse(&out).unwrap();
        let from = message.headers().from().unwrap().first().unwrap();
        assert_eq!(from.name(), Some(name));
        assert_eq!(message.headers().from().unwrap().mailboxes().count(), 1);
    }

    #[test]
    fn original_from_survives_special_characters() {
        let mut forward = forward();
        let name = "Jörg \"J\" Müller, Dr. (sehr wichtig)";
        forward.x_original_from = addr(Some(name), "joerg@example.org");
        let mail = [&b"X-Original-From: forged@example.org\n"[..], MAIL].concat();
        let out = rewrite(&mail, &list(), &forward).unwrap();
        assert!(out.is_ascii(), "{:?}", String::from_utf8_lossy(&out));
        let message = MessageParser::new().parse(&out).unwrap();
        assert_eq!(message.headers().all("X-Original-From").count(), 1);
        // Read as an address header, like `From`.
        let value = message
            .headers()
            .get("X-Original-From")
            .unwrap()
            .raw_value();
        let raw = [b"From:", value, b"\r\n\r\n"].concat();
        let parsed = MessageParser::new().parse(&raw).unwrap();
        let original = parsed.headers().from().unwrap().first().unwrap();
        assert_eq!(original.name(), Some(name));
        assert_eq!(original.address(), Some("joerg@example.org"));
    }

    #[test]
    fn drops_the_check_results_of_the_original() {
        let checks = b"Authentication-Results: mx; dmarc=pass header.from=example.org\n\
ARC-Seal: i=1; a=rsa-sha256; b=abc\n\
X-Spam: Yes\n\
X-Spam-Status: Yes, score=10\n\
X-Rspamd-Action: add header\n\
X-Spamd-Bar: +++\n";
        let mail = [&checks[..], MAIL].concat();
        let out = rewrite(&mail, &list(), &forward()).unwrap();
        let message = MessageParser::new().parse(&out).unwrap();
        let headers = message.headers();
        for name in [
            "Authentication-Results",
            "ARC-Seal",
            "X-Spam",
            "X-Spam-Status",
            "X-Rspamd-Action",
        ] {
            assert!(headers.get(name).is_none(), "{name} kept");
        }
        // only similar names are kept
        assert!(headers.get("X-Spamd-Bar").is_some());
    }

    #[test]
    fn keeps_the_markers_of_earlier_lists() {
        let mail = [b"X-Russell-List: id-other.lists.qed-verein.de\n", MAIL].concat();
        let out = rewrite(&mail, &list(), &forward()).unwrap();
        let message = MessageParser::new().parse(&out).unwrap();
        let markers: Vec<_> = message
            .headers()
            .all(LIST_MARKER_HEADER)
            .map(|h| String::from_utf8_lossy(h.raw_value()).trim().to_string())
            .collect();
        assert_eq!(
            markers,
            [
                "id-other.lists.qed-verein.de",
                "id-wuerzburg27.lists.qed-verein.de"
            ]
        );
    }

    #[test]
    fn no_reply_to_header_if_empty() {
        let mut forward = forward();
        forward.reply_to.clear();
        let out = rewrite(MAIL, &list(), &forward).unwrap();
        let message = MessageParser::new().parse(&out).unwrap();
        assert!(message.headers().reply_to().is_none());
    }

    #[test]
    fn handles_mail_without_body() {
        let out = rewrite(b"From: a@example.org\nSubject: x\n", &list(), &forward()).unwrap();
        assert!(out.ends_with(b"\r\n\r\n"));
    }
}

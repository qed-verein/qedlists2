use std::fmt::{Display, Formatter};
use std::hash::{Hash, Hasher};

/// Longest display name (in characters) we show in an attribution.
/// A long display name could be an attempt to hide the actual the
/// relevant part (the mail address and reply-to) by pushing them
/// so far to the right that it's cut off by the mail program.
const MAX_NAME_CHARS: usize = 40;

#[derive(Debug, Clone)]
pub struct MailAddress {
    display_name: Option<String>,
    local_part: String,
    domain: String,
    ident: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("Invalid email address: {0}")]
pub struct InvalidAddress(pub String);

impl MailAddress {
    pub fn new(address: &str) -> Result<Self, InvalidAddress> {
        match address.rsplit_once('@') {
            Some((local_part, domain)) if !local_part.is_empty() && !domain.is_empty() => {
                Ok(Self {
                    display_name: None,
                    local_part: local_part.into(),
                    domain: domain.into(),
                    ident: None,
                })
            }
            _ => Err(InvalidAddress(address.into())),
        }
    }

    pub fn parse_with_ident(address: &str) -> Result<Self, InvalidAddress> {
        let mut parsed = Self::new(address)?;
        if let Some((local_part, ident)) = parsed.local_part.split_once('+')
            && !local_part.is_empty()
            && !ident.is_empty()
        {
            parsed.ident = Some(ident.into());
            parsed.local_part = local_part.into();
        }
        Ok(parsed)
    }

    pub fn with_name(name: impl Into<String>, address: &str) -> Result<Self, InvalidAddress> {
        Ok(Self::new(address)?.set_display_name(Some(name.into())))
    }

    pub fn display_name(&self) -> Option<&str> {
        self.display_name.as_deref()
    }

    pub fn local_part(&self) -> &str {
        &self.local_part
    }

    pub fn domain(&self) -> &str {
        &self.domain
    }

    pub fn address(&self) -> String {
        format!("{}@{}", self.local_part, self.domain)
    }

    /// The address including the ident as `local+ident@domain`, if there is one.
    pub fn address_with_ident(&self) -> String {
        match &self.ident {
            Some(ident) => format!("{}+{}@{}", self.local_part, ident, self.domain),
            None => self.address(),
        }
    }

    /// Name to show for a forwarded mail: the display name (or the local part
    /// if there is none) followed by the address with `@` replaced, so mail
    /// programs don't see a second address in the name.
    pub fn attribution_name(&self) -> String {
        format!("{} ({})", self.short_name(), self.obfuscated())
    }

    /// Like [`Self::attribution_name`], but also shows where replies go if
    /// that is not this address: `Name (from [at] a.org -> reply [at] b.org)`.
    pub fn attribution_name_replying_to(&self, reply_target: &MailAddress) -> String {
        if reply_target == self {
            return self.attribution_name();
        }
        format!(
            "{} ({} -> {})",
            self.short_name(),
            self.obfuscated(),
            reply_target.obfuscated()
        )
    }

    fn short_name(&self) -> String {
        let name = self.display_name().unwrap_or(&self.local_part);
        if name.chars().count() <= MAX_NAME_CHARS {
            return name.to_string();
        }
        let short: String = name.chars().take(MAX_NAME_CHARS).collect();
        format!("{}...", short.trim_end())
    }

    /// The address with `@` replaced by ` [at] `.
    fn obfuscated(&self) -> String {
        self.address().replace('@', " [at] ")
    }

    pub fn ident(&self) -> Option<&str> {
        self.ident.as_deref()
    }

    pub fn set_display_name(mut self, display_name: Option<String>) -> Self {
        self.display_name = display_name.filter(|name| !name.is_empty());
        self
    }

    pub fn set_ident(mut self, ident: Option<String>) -> Self {
        self.ident = ident;
        self
    }
}

impl Display for MailAddress {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match &self.display_name {
            Some(name) => write!(f, "{name} <{}>", self.address()),
            None => write!(f, "{}", self.address()),
        }
    }
}

impl PartialEq for MailAddress {
    fn eq(&self, other: &Self) -> bool {
        self.local_part.eq_ignore_ascii_case(&other.local_part)
            && self.domain.eq_ignore_ascii_case(&other.domain)
    }
}

impl Eq for MailAddress {}

impl Hash for MailAddress {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.local_part.to_ascii_lowercase().hash(state);
        self.domain.to_ascii_lowercase().hash(state);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_displays() {
        let addr = MailAddress::with_name("Foo Bar", "foo@qed-verein.de").unwrap();
        assert_eq!(addr.display_name(), Some("Foo Bar"));
        assert_eq!(addr.address(), "foo@qed-verein.de");
        assert_eq!(addr.to_string(), "Foo Bar <foo@qed-verein.de>");
        assert_eq!(addr.ident(), None);
    }

    #[test]
    fn new_does_not_parse_ident() {
        let addr = MailAddress::new("list+abc@qed-verein.de").unwrap();
        assert_eq!(addr.local_part(), "list+abc");
        assert_eq!(addr.ident(), None);
        assert_eq!(addr.address_with_ident(), "list+abc@qed-verein.de");
    }

    #[test]
    fn parse_with_ident_splits_ident() {
        let addr = MailAddress::parse_with_ident("list+abc+def@qed-verein.de").unwrap();
        assert_eq!(addr.local_part(), "list");
        assert_eq!(addr.ident(), Some("abc+def"));
        assert_eq!(addr.address(), "list@qed-verein.de");
        assert_eq!(addr.address_with_ident(), "list+abc+def@qed-verein.de");
    }

    #[test]
    fn parse_with_ident_without_ident() {
        for input in [
            "list@qed-verein.de",
            "list+@qed-verein.de",
            "+abc@qed-verein.de",
        ] {
            let addr = MailAddress::parse_with_ident(input).unwrap();
            assert_eq!(addr.ident(), None);
            assert_eq!(addr.address(), input);
        }
    }

    #[test]
    fn attribution_name_hides_the_at() {
        let named = MailAddress::with_name("Offizielle Behörde", "spam@haxxor.com").unwrap();
        assert_eq!(
            named.attribution_name(),
            "Offizielle Behörde (spam [at] haxxor.com)"
        );
        let unnamed = MailAddress::new("spam@haxxor.com").unwrap();
        assert_eq!(unnamed.attribution_name(), "spam (spam [at] haxxor.com)");
    }

    #[test]
    fn attribution_name_shortens_long_names() {
        let long = MailAddress::with_name(format!("Ä{}  b", "x".repeat(38)), "a@b.c").unwrap();
        assert_eq!(
            long.attribution_name(),
            format!("Ä{}... (a [at] b.c)", "x".repeat(38))
        );
        let exact = MailAddress::with_name("y".repeat(40), "a@b.c").unwrap();
        assert_eq!(
            exact.attribution_name(),
            format!("{} (a [at] b.c)", "y".repeat(40))
        );
    }

    #[test]
    fn attribution_name_shows_a_different_reply_target() {
        let from = MailAddress::with_name("Max", "max@example.org").unwrap();
        let other = MailAddress::with_name("Someone", "other@example.net").unwrap();
        assert_eq!(
            from.attribution_name_replying_to(&other),
            "Max (max [at] example.org -> other [at] example.net)"
        );
        let same = MailAddress::with_name("Other Name", "MAX@example.org").unwrap();
        assert_eq!(
            from.attribution_name_replying_to(&same),
            "Max (max [at] example.org)"
        );
    }

    #[test]
    fn rejects_invalid() {
        assert!(MailAddress::new("nope").is_err());
        assert!(MailAddress::new("@domain").is_err());
        assert!(MailAddress::new("user@").is_err());
    }

    #[test]
    fn equality_ignores_name_ident_and_case() {
        let a = MailAddress::with_name("A", "Foo@QED-verein.de").unwrap();
        let b = MailAddress::new("foo@qed-verein.de")
            .unwrap()
            .set_ident(Some("x".into()));
        assert_eq!(a, b);
    }
}

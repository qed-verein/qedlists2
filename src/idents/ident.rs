/// Identifies a stored original in a reply address (`list+ident@domain`).
/// Always lowercase, since mail programs may change the case of an address.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::Type)]
#[sqlx(transparent)]
pub struct Ident(String);

impl Ident {
    /// Accepts any text: one that is not an ident of ours is just not found in
    /// the store, so the mail is rejected and not taken for a new one.
    pub fn new(s: &str) -> Self {
        Self(s.to_ascii_lowercase())
    }

    pub(super) fn underlying_ref(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for Ident {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.underlying_ref())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    pub fn differently_cased_ascii_idents_compare_equal() {
        let lowercase = Ident::new("don't get on my case");
        let uppercase = Ident::new("DON'T GET ON MY CASE");
        let middlecase = Ident::new("DOn'T gEt On mY CasE");

        assert_eq!(lowercase, middlecase);
        assert_eq!(lowercase, uppercase);
        assert_eq!(uppercase, middlecase);
    }
}

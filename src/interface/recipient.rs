use super::{InvalidAddress, MailAddress};
use crate::idents::ident::Ident;
use std::fmt::{Display, Formatter};

/// The address of ours that a mail was delivered to, split into the address of
/// the list and the ident.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListRecipient {
    address: MailAddress,
    ident: Option<Ident>,
}

impl ListRecipient {
    /// Splits `list+ident@domain` at the first `+`.
    pub fn parse(text: &str) -> Result<Self, InvalidAddress> {
        let full = MailAddress::new(text)?;
        match full.local_part().split_once('+') {
            Some((list, ident)) if !list.is_empty() && !ident.is_empty() => Ok(Self {
                address: MailAddress::new(&format!("{list}@{}", full.domain()))?,
                ident: Some(Ident::new(ident)),
            }),
            _ => Ok(Self {
                address: full,
                ident: None,
            }),
        }
    }

    pub fn address(&self) -> &MailAddress {
        &self.address
    }

    pub fn ident(&self) -> Option<&Ident> {
        self.ident.as_ref()
    }
}

/// The whole address, including the ident.
impl Display for ListRecipient {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match &self.ident {
            Some(ident) => write!(f, "{}", self.address.clone().with_ident(ident)),
            None => write!(f, "{}", self.address),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_the_ident_at_the_first_plus() {
        let recipient = ListRecipient::parse("list+abc+def@qed-verein.de").unwrap();
        assert_eq!(recipient.address().address(), "list@qed-verein.de");
        assert_eq!(recipient.ident(), Some(&Ident::new("abc+def")));
        assert_eq!(recipient.to_string(), "list+abc+def@qed-verein.de");
    }

    #[test]
    fn without_ident() {
        for input in [
            "list@qed-verein.de",
            "list+@qed-verein.de",
            "+abc@qed-verein.de",
        ] {
            let recipient = ListRecipient::parse(input).unwrap();
            assert_eq!(recipient.ident(), None);
            assert_eq!(recipient.address().address(), input);
            assert_eq!(recipient.to_string(), input);
        }
    }

    #[test]
    fn rejects_invalid_addresses() {
        assert!(ListRecipient::parse("list+abc").is_err());
        assert!(ListRecipient::parse("List <list+abc@qed-verein.de>").is_err());
    }
}

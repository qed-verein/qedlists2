#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("SqlError: {0}")]
    SqlError(#[from] sqlx::error::Error),
    #[error("Invalid kind {kind} for mailinglist {name}")]
    InvalidKind { kind: String, name: String },
    #[error("Missing displayname for mailinglist {0}")]
    MissingDisplayname(String),
    #[error("Missing address for mailinglist {0}")]
    MissingAddress(String),
    #[error("Title {title} of mailinglist does not end in -teilis")]
    InvalidTitle { title: String },
    #[error("Invalid address {address} for mailinglist {name}")]
    InvalidAddress { address: String, name: String },
}

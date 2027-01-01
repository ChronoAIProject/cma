//! Retained credential rows and their removal when a Sandbox retires.

pub mod identity;
pub mod key;
#[doc(hidden)]
pub mod rules;
pub mod settlement;
#[doc(hidden)]
pub mod settlement_rules;

/// Why a retired credential row was not accepted or removed.
#[derive(Debug)]
pub enum RetiredCredentialError {
    /// A stored row does not match the retiring Sandbox.
    Custody,
    /// A row changed before its removal was acknowledged.
    Superseded,
    Mongo(mongodb::error::Error),
}

impl From<mongodb::error::Error> for RetiredCredentialError {
    // formal: no decision — Keep the original driver error.
    fn from(error: mongodb::error::Error) -> Self {
        Self::Mongo(error)
    }
}

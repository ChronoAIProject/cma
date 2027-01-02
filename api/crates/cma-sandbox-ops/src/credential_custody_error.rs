//! Error selection for retained credential custody reads.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("credential_custody_error_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CredentialCustodyError {
    Duplicate,
    Unavailable(String),
    Corrupt(String),
}

impl std::fmt::Display for CredentialCustodyError {
    // formal: no decision — Render the stored error variant with its original text and detail.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Duplicate => formatter.write_str("credential generation already exists"),
            Self::Unavailable(detail) => {
                write!(formatter, "credential custody unavailable: {detail}")
            }
            Self::Corrupt(detail) => write!(
                formatter,
                "stored credential custody is not usable: {detail}"
            ),
        }
    }
}

impl std::error::Error for CredentialCustodyError {}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CustodyRefusal {
    Unavailable(String),
    Security(String),
}

/// Rule — Keep the unavailable or corrupt detail and give a duplicate the retained generation-conflict detail.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    credential_custody_error_result(error, result),
))]
pub fn credential_custody_error(error: CredentialCustodyError) -> CustodyRefusal {
    match error {
        CredentialCustodyError::Unavailable(detail) => CustodyRefusal::Unavailable(detail),
        CredentialCustodyError::Duplicate => {
            let mut detail = String::new();
            detail.push_str("credential generation conflict");
            CustodyRefusal::Unavailable(detail)
        }
        CredentialCustodyError::Corrupt(detail) => CustodyRefusal::Security(detail),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageCustodyRefusal {
    RetryAfterSeconds(u64),
    Fatal,
}

/// Rule — Retry an unavailable Image credential custody read after one second; every other custody error is fatal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    image_credential_custody_error_result(error, result),
))]
pub fn image_credential_custody_error(error: &CredentialCustodyError) -> ImageCustodyRefusal {
    match error {
        CredentialCustodyError::Unavailable(_) => ImageCustodyRefusal::RetryAfterSeconds(1),
        CredentialCustodyError::Duplicate | CredentialCustodyError::Corrupt(_) => {
            ImageCustodyRefusal::Fatal
        }
    }
}

//! NyxID wire protocol and bounded connection evidence reads for Trigger Launches.

pub mod catalog;
mod credentials;
pub mod github;
mod handoff;
pub mod handoff_rules;
pub mod owner_credential_rules;
pub use handoff::HandoffService;
pub mod protocol;
pub mod read_retry;
mod requestable;
pub mod requestable_rules;
mod requirements;
pub mod requirements_rules;
pub mod response;
mod transport;
pub use transport::NyxidTransport;

use layer2_core::trigger_domain::ServiceConnectionError;

use self::owner_credential_rules::{owner_credential, OwnerCredentialRefusal};

pub const PROVIDER_UNAVAILABLE: &str = "NyxID request failed";
const PROVIDER_MALFORMED: &str = "NyxID response was not usable";

pub fn unavailable(detail: &str) -> ServiceConnectionError {
    ServiceConnectionError::Unavailable(detail.to_owned())
}

/// Require the credential returned by the owner-scoped lookup before a provider request.
// formal: blocked — String allocation for ServiceConnectionError::Unavailable | owner_credential_result | owner_credential_admission_preserves_identity_and_refusals
pub fn require_owner_credential<T, E>(
    lookup: Result<Option<T>, E>,
) -> Result<T, ServiceConnectionError> {
    owner_credential(lookup).map_err(|error| match error {
        OwnerCredentialRefusal::Missing => ServiceConnectionError::Refused,
        OwnerCredentialRefusal::Unavailable(detail) => unavailable(detail),
    })
}

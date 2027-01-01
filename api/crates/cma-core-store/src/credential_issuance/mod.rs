//! Durable no-resend custody for a managed credential obligation.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use layer2_core::{sandbox::RetirementAuthorityVersion, SandboxId, SubjectId};
use serde::{Deserialize, Serialize};

pub mod admission;
pub mod admission_rules;
pub mod issued;
pub mod issued_rules;
pub mod legacy;
pub mod purge;
pub mod purge_rules;
pub mod record;
pub mod rejected_mint;
pub mod rejected_mint_rules;
pub mod rules;

pub const COLLECTION: &str = "sandbox_credential_issuance";
/// Encrypted credentials awaiting delivery to their Sandbox.
pub const CREDENTIALS: &str = "sandbox_credentials";
/// Provider keys that lost a custody race and wait for revocation.
pub const REVOCATIONS: &str = "sandbox_credential_revocations";

/// Durable identity of a credential issuance attempt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(
    not(verus_keep_ghost),
    serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)
)]
pub enum IssuanceIdentity {
    Prepared {
        provider_identity: String,
        request_digest: String,
    },
    /// An old worker may have dispatched without recording a request. Preserve
    /// that uncertainty rather than inventing a digest or a no-send proof.
    LegacyUnobserved,
}

/// Recorded progress of a managed credential issuance.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum IssuanceState {
    Unknown,
    Accepted,
}

/// Durable no-resend custody for a managed credential obligation.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct CredentialIssuance {
    pub operation_id: String,
    pub sandbox_id: SandboxId,
    pub owner: SubjectId,
    pub generation: u64,
    pub identity: IssuanceIdentity,
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub owner_authority: Option<RetirementAuthorityVersion>,
    pub original_holder: String,
    pub original_fence: u64,
    pub created_at: String,
    pub next_check_at: String,
    pub state: IssuanceState,
}

/// Why stored credential custody cannot be used.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(thiserror::Error))]
pub enum CredentialCustodyError {
    #[cfg_attr(not(verus_keep_ghost), error("credential generation already exists"))]
    Duplicate,
    #[cfg_attr(not(verus_keep_ghost), error("credential custody unavailable: {0}"))]
    Unavailable(String),
    #[cfg_attr(
        not(verus_keep_ghost),
        error("stored credential custody is not usable: {0}")
    )]
    Corrupt(String),
}

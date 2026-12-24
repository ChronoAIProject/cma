//! Definitions that move to `cma-core-store`.

use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum IssuanceState {
    Unknown,
    Accepted,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum IssuanceIdentity {
    Prepared {
        provider_identity: String,
        request_digest: String,
    },
    /// An old worker may have dispatched without recording a request. Preserve
    /// that uncertainty rather than inventing a digest or a no-send proof.
    LegacyUnobserved,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CredentialIssuance {
    pub operation_id: String,
    pub sandbox_id: SandboxId,
    pub owner: SubjectId,
    pub generation: u64,
    pub identity: IssuanceIdentity,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_authority: Option<layer2_core::sandbox::RetirementAuthorityVersion>,
    pub original_holder: String,
    pub original_fence: u64,
    pub created_at: String,
    pub next_check_at: String,
    pub state: IssuanceState,
}

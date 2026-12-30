use super::*;
use crate::SubjectId;
use serde::{Deserialize, Serialize};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct ResourceAuthorityObservation {
    pub capabilities: Vec<ResourceCapability>,
    pub basis: ResourceAuthorizationBasis,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(
    not(verus_keep_ghost),
    serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)
)]
pub enum ResourceAuthorizationBasis {
    PersonalOwner,
    GlobalOperator,
    ExternalBinding {
        binding_id: String,
        generation: u64,
    },
    ShareRecipient {
        subject: SubjectId,
        share: ResourceGrantObservation,
    },
    Organization {
        issuer: String,
        organization: SubjectId,
        role: OrganizationRole,
        observed_at: String,
        expires_at: String,
        /// None denotes the owning organization. A share records its exact
        /// revision and mode, independently of credential custody revisions.
        share: Option<ResourceGrantObservation>,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct ResourceGrantObservation {
    pub id: String,
    pub revision: u64,
    pub mode: ShareMode,
    pub selector: ResourceSelector,
}

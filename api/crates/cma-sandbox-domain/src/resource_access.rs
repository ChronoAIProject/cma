use cma_types::{resource_access::ResourceActor, SubjectId};
use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

pub mod lineage;
pub mod lineage_rules;

/// Explicit organization evidence belongs in the atomic new-Sandbox admission.
/// This is never inferred from a subject string or a configuring human's name.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct OrganizationOwnershipEvidence {
    pub issuer: String,
    pub organization: SubjectId,
    pub admitted_by: ResourceActor,
    pub verified_at: String,
}

//! The stored IDs and fields belonging to one canary policy.

use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("canary_policy_fields_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum CanaryLane {
    Agent,
    DebianDesktop,
}

impl CanaryLane {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures canary_lane_name_rule(self, result)))]
    pub fn name(self) -> &'static str {
        match self {
            Self::Agent => "agent",
            Self::DebianDesktop => "debian_desktop",
        }
    }

    /// The dotted field used by both readers and updates of the admission record.
    // formal: core — Prefix the lane's proved stored field name with the fixed namespace. | canary_policy_fields::CanaryLane::name
    pub fn path(self) -> String {
        format!("{OWNER_SLOTS}.{}", self.name())
    }
}

pub(crate) const OWNER_SLOTS: &str = "runtime_canary_slots";

/// The two independent policy records in the Settings collection.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CanaryPolicyKind {
    Fresh,
    Retained,
}

impl CanaryPolicyKind {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures canary_policy_id_rule(self, result)))]
    pub fn id(self) -> &'static str {
        match self {
            Self::Fresh => "runtime_canary_policy_v1",
            Self::Retained => "retained_runtime_canary_policy_v1",
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CanaryPolicyAuthority<'a> {
    pub kind: CanaryPolicyKind,
    pub schema_version: i64,
    pub revision: i64,
    pub catalog_sha256: &'a str,
    pub owner_scope_sha256: &'a str,
}

/// A malformed or missing stored field contributes no matching authority.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct CanaryPolicyObservation<'a> {
    pub id: Option<&'a str>,
    pub schema_version: Option<i64>,
    pub revision: Option<i64>,
    pub open: Option<bool>,
    pub catalog_sha256: Option<&'a str>,
    pub owner_scope_sha256: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(answer =>
    ensures canary_policy_authority_rule(expected, stored, answer),
))]
pub fn canary_policy_authorizes(
    expected: &CanaryPolicyAuthority<'_>,
    stored: &CanaryPolicyObservation<'_>,
) -> bool {
    let (Some(id), Some(catalog), Some(owner_scope)) =
        (stored.id, stored.catalog_sha256, stored.owner_scope_sha256)
    else {
        return false;
    };
    id == expected.kind.id()
        && stored.schema_version == Some(expected.schema_version)
        && stored.revision == Some(expected.revision)
        && stored.open == Some(true)
        && catalog == expected.catalog_sha256
        && owner_scope == expected.owner_scope_sha256
}

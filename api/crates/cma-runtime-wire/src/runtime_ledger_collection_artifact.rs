//! An immutable locator for retained original collection bytes. Validation is
//! structural only: neither this reference nor its hashes grant maintenance.
use serde::{Deserialize, Serialize};

use crate::canonical_uuid::canonical_uuid;
use crate::runtime_ledger_collection::{
    MAX_COLLECTION_CANDIDATE_BYTES, MAX_COLLECTION_OBSERVATION_BYTES, MAX_COLLECTION_REQUEST_BYTES,
};
use crate::runtime_ledger_maintenance::valid_sha256;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("runtime_ledger_collection_artifact_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const LEDGER_COLLECTION_ARTIFACT_FORMAT: &str = "runtime-ledger-collection-reference-v1";

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct LedgerCollectionArtifactReferenceV1 {
    pub format: String,
    pub archive_id: String,
    pub archive_version: u8,
    pub operation_id: String,
    pub group_key: String,
    pub binding_sha256: String,
    pub plan_sha256: String,
    pub artifacts_sha256: String,
    /// Candidate, request and observation lengths, in this order.
    pub artifact_lengths: [u64; 3],
}

impl LedgerCollectionArtifactReferenceV1 {
    // Rule — Require versioned archive and operation identities, exact digest fields, and positive ordered artifact lengths within the separate byte bounds.
    #[cfg_attr(verus_keep_ghost, verus_spec(result =>
        ensures result == collection_artifact_rule(self),
    ))]
    pub fn validate(&self) -> bool {
        let [candidate, request, observation] = self.artifact_lengths;
        self.format.as_str() == LEDGER_COLLECTION_ARTIFACT_FORMAT
            && self.archive_version == 3
            && canonical_uuid(self.archive_id.as_str())
            && canonical_uuid(self.operation_id.as_str())
            && valid_sha256(self.group_key.as_str())
            && valid_sha256(self.binding_sha256.as_str())
            && valid_sha256(self.plan_sha256.as_str())
            && valid_sha256(self.artifacts_sha256.as_str())
            && (1..=MAX_COLLECTION_CANDIDATE_BYTES as u64).contains(&candidate)
            && (1..=MAX_COLLECTION_REQUEST_BYTES as u64).contains(&request)
            && (1..=MAX_COLLECTION_OBSERVATION_BYTES as u64).contains(&observation)
    }
}

// Operational diagnostics expose only fixed labels, hashes and byte counts.
impl std::fmt::Debug for LedgerCollectionArtifactReferenceV1 {
    // formal: blocked — Render only the binding, group, plan and artifact digests and artifact lengths. | formatting | std::fmt owns debug-struct formatting and writes. | ledger_hex::ledger_collection_artifact_retains_exact_length_bounds
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LedgerCollectionArtifactReferenceV1")
            .field("binding_sha256", &self.binding_sha256)
            .field("group_key", &self.group_key)
            .field("plan_sha256", &self.plan_sha256)
            .field("artifacts_sha256", &self.artifacts_sha256)
            .field("artifact_lengths", &self.artifact_lengths)
            .finish_non_exhaustive()
    }
}
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl serde::Serialize for LedgerCollectionArtifactReferenceV1 { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for LedgerCollectionArtifactReferenceV1 { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }

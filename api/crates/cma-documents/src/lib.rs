//! Agent Manager's durable documents and immutable source storage.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

mod codec;
pub mod rules;

pub mod agent_artifact_admission;
pub mod agent_artifact_ancestry;
pub mod agent_artifact_authority;
pub mod agent_artifact_envelope;
pub mod agent_artifact_policy;
pub mod agent_artifact_records;
pub mod agent_artifact_requests;
pub mod agent_artifact_store_page;
pub mod agent_artifact_transaction;
pub mod agent_artifacts;
pub mod answer_deliverables;
pub mod deliverable_integrity;
pub mod deliverable_lookup;
pub mod deliverable_path_policy;
pub mod deliverable_read_target;
pub mod deliverable_receipt;
pub mod deliverable_reference;
pub mod deliverable_reference_rules;
pub mod deliverable_status;
pub mod deliverable_runtime_authority;
pub mod document_artifacts;
#[cfg(feature = "storage")]
pub mod document_storage;
pub mod media;
mod media_rules;
#[cfg(feature = "storage")]
pub mod mongo_store;

use cma_types::{
    rfc3339_at, seconds_from_rfc3339, Authorization, Caller, Capability, PublicIdentity,
    StoreError, SubjectId,
};

// formal: no decision — Read the system clock and format it with the shared clock.
fn now_rfc3339() -> String {
    rfc3339_at(std::time::SystemTime::now())
}

#[cfg(all(test, feature = "storage"))]
#[path = "../../cma-auth/src/dependency_test_support.rs"]
mod dependency_test_support;

#[cfg(all(test, feature = "storage"))]
#[path = "../../cma/src/store/test_visibility.rs"]
mod test_visibility;

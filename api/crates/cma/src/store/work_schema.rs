//! Bind the ordinary-work envelope to the worker's operation types and the store switches.

use crate::sandbox::worker::execution::persisted_sandbox_status;
use cma_core_store::work_schema::envelope;
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::Sandbox;
use mongodb::bson::Document;

pub(crate) use admitted::ActiveReceiverPurpose;
pub(super) use cma_core_store::work_schema::sandbox_terminal_receipt_fence;
pub(super) use envelope::{
    add_runtime_generation, for_collection, query, read, require, runtime_generation_matches,
    sandbox_version, take_record, version, versions, MANAGED_MACHINE_ORIGIN_VERSION,
    PREPARED_VERSION, RENEWED_VERSION, RUNTIME_IMAGE_ORIGIN_VERSION, RUNTIME_MIGRATION_VERSION,
    SANDBOX_VERSIONS,
};

pub(super) mod admitted;
pub(crate) mod credential_maintenance;
pub(super) mod floor;
#[cfg(test)]
mod settled_rollback_tests;

/// Widen a filter for a caller that knows only the name of its collection.
pub(super) fn for_named(collection: &str, filter: Document) -> Document {
    if envelope::rules::collection_has_envelope(collection) {
        query(filter)
    } else {
        filter
    }
}

pub(super) fn sandbox_operation_lease(
    document: &Document,
) -> Result<Option<ActiveOpLease>, SandboxStoreError> {
    envelope::sandbox_operation_lease(document, persisted_sandbox_status)
}

pub(super) fn hydrate_sandbox_operation(
    sandbox: &mut Sandbox,
    document: &Document,
) -> Result<(), SandboxStoreError> {
    envelope::hydrate_sandbox_operation(
        sandbox,
        document,
        persisted_sandbox_status,
        super::agent_receiver_pause::committed_revive_failure,
    )
}

pub(super) use cma_core_store::work_schema::numbered_phase::operation_phase_filter as sandbox_phase_filter;

impl super::sandbox_mongo::MongoSandboxStore {
    pub(crate) fn with_renewable_work(mut self, enabled: bool) -> Self {
        self.renewable_work = enabled;
        self
    }

    pub(crate) fn with_workspace_authority_retry(mut self, enabled: bool) -> Self {
        self.workspace_authority_retry = enabled;
        self
    }
}

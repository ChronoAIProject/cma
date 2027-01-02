//! The Sandbox store port over the Core Store row codec.

use cma_core_store::sandbox_storage::sandbox_records::{self, SandboxRowSchema};
use futures_util::TryStreamExt;
use layer2_core::ids::{SandboxId, SubjectId};
use layer2_core::profiles::{WorkspaceProfileRef, WorkspaceProfileSnapshot};
use layer2_core::sandbox::store::{
    Page, PageRequest, SandboxAdmissionName, SandboxAdmissionReplay, SandboxStore,
    SandboxStoreError, MAX_PAGE_SIZE,
};
use layer2_core::sandbox::Sandbox;
use mongodb::bson::{doc, Bson, Document};
use mongodb::{ClientSession, Collection, IndexModel};

use super::sandbox_mongo::{is_duplicate_key, MongoSandboxStore};
use super::sandbox_transactions::ApplyError;
use super::work_schema;
use crate::sandbox::{legacy_credentials::SandboxCredentialProvenance, CredentialError};

mod operation_readback_adapter;

pub(super) use sandbox_records::{sandbox_origin_fields, valid_admitted_workspace_profile};

/// The envelope and the detached Home check still have their owners in this crate.
pub(super) const SCHEMA: SandboxRowSchema = SandboxRowSchema {
    version: work_schema::sandbox_version,
    read: work_schema::read::<Sandbox>,
    take: work_schema::take_record::<Sandbox>,
    hydrate: work_schema::hydrate_sandbox_operation,
    add_generation: work_schema::add_runtime_generation,
    generation_matches: work_schema::runtime_generation_matches,
    quarantined: super::sandbox_quarantine::contains,
    detached_home: super::warm_pools_v2::detached_home::validate_row,
};

pub(super) fn sandbox_indexes() -> Vec<IndexModel> {
    sandbox_records::sandbox_indexes(cma_service_migrations::atomic_lifecycle::revive_drain_index())
}

pub(super) async fn ensure_indexes(
    collection: &Collection<Document>,
) -> Result<(), layer2_core::StoreError> {
    crate::store::schema::startup_indexes(collection, sandbox_indexes())
        .await
        .map_err(|error| layer2_core::StoreError::Unavailable(format!("sandbox indexes: {error}")))
}

pub(super) fn sandbox_document(
    sandbox: &Sandbox,
    last_seq: u64,
) -> Result<Document, SandboxStoreError> {
    sandbox_records::sandbox_document(sandbox, last_seq, SCHEMA)
}

pub(super) fn admitted_sandbox_document(
    sandbox: &Sandbox,
    last_seq: u64,
    admission_name: &SandboxAdmissionName,
    admission_fingerprint: &str,
) -> Result<Document, SandboxStoreError> {
    sandbox_records::admitted_sandbox_document(
        sandbox,
        last_seq,
        admission_name,
        admission_fingerprint,
        SCHEMA,
    )
}

pub(super) fn read_sandbox(document: &Document) -> Result<Sandbox, SandboxStoreError> {
    sandbox_records::read_sandbox(document, SCHEMA)
}

pub(super) fn read_list_sandbox(document: &mut Document) -> Result<Sandbox, SandboxStoreError> {
    sandbox_records::read_list_sandbox(document, SCHEMA)
}

pub(super) fn read_sandbox_admission_replay(
    document: &Document,
) -> Result<SandboxAdmissionReplay, SandboxStoreError> {
    sandbox_records::read_sandbox_admission_replay(document, SCHEMA)
}

pub(super) fn sandbox_replacement_fields(sandbox: &Sandbox) -> Result<Document, SandboxStoreError> {
    sandbox_records::sandbox_replacement_fields(sandbox, SCHEMA)
}

pub(super) async fn read_admitted_workspace_profile(
    store: &MongoSandboxStore,
    session: &mut mongodb::ClientSession,
    reference: &WorkspaceProfileRef,
) -> Result<WorkspaceProfileSnapshot, ApplyError> {
    let database = store.client.database(&store.sandboxes.namespace().db);
    let row = database
        .collection::<Document>(crate::store::sandbox_mongo::WORKSPACE_PROFILE_REVISIONS)
        .find_one(
            doc! { "profile_id": reference.id.as_str(), "revision": i64::from(reference.revision) },
        )
        .session(session)
        .await
        .map_err(ApplyError::Driver)?
        .ok_or_else(|| ApplyError::Domain(SandboxStoreError::Conflict))?;
    let revision = crate::store::workspace_profiles::read_revision(&row)
        .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string())))?;
    Ok(WorkspaceProfileSnapshot::from(&revision))
}

pub(super) mod capacity;
mod implementation;

#[async_trait::async_trait]
impl SandboxCredentialProvenance for MongoSandboxStore {
    // formal: blocked — Require ordinary provenance before credential effects. | MongoDB provenance read | Pass Core Store's observed result to cma_core_store::legacy_sandbox::rules::require_ordinary_credentials and preserve its exact refusal as CredentialError::Unavailable. | store::sandboxes_tests::ordinary_credential_gate_refuses_channel_and_missing_rows
    async fn require_ordinary(&self, sandbox_id: &SandboxId) -> Result<(), CredentialError> {
        let ordinary = self
            .core()
            .ordinary_sandbox_credentials(sandbox_id, read_sandbox)
            .await
            .map_err(|error| CredentialError::Unavailable(error.to_string()))?;
        cma_core_store::legacy_sandbox::rules::require_ordinary_credentials(ordinary)
            .map_err(|reason| CredentialError::Unavailable(reason.into()))
    }
}

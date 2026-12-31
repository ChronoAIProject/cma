//! Give the control lineage of Core Store this store's records.

use cma_core_store::agent_control_lineage::{
    fence::{fence_lineage, FencePurpose},
    snapshot::{self, LineageReaders},
};
pub(in crate::store) use cma_core_store::agent_control_lineage::{
    has_settled_agent_delete, matches_retained_runtime, settled_startup_authority,
    snapshot::{ControlSnapshot, LineageError},
};
use layer2_core::sandbox::store::{AgentControlTarget, SandboxStoreError};
use layer2_core::sandbox::{lifecycle::ActiveOpLease, Agent};
use mongodb::bson::{doc, Document};
use mongodb::options::ReadConcern;

use super::agents::read_agent;
use super::sandbox_mongo::{record_bson, signed, MongoSandboxStore};
use super::sandboxes::read_sandbox;

/// The decoders of the rows that this store still owns.
pub(super) const READERS: LineageReaders = LineageReaders {
    agent: read_agent,
    sandbox: read_sandbox,
};

/// Confirm an ambiguous terminal commit using the exact lease and successor row.
pub(super) async fn read_settled_agent_delete(
    store: &MongoSandboxStore,
    previous: &Agent,
    lease: &ActiveOpLease,
    finality: Document,
    operation_time: mongodb::bson::Timestamp,
    history: &super::agent_control_transaction::restart_publication::RecordedRestart,
) -> Result<bool, SandboxStoreError> {
    let revision = previous
        .revision
        .checked_add(1)
        .ok_or(SandboxStoreError::Conflict)?;
    let filter = doc! {"$and": [doc! {
        "_id": previous.id.as_str(),
        "owner": previous.owner.as_str(),
        "sandbox_id": previous.sandbox_id.as_str(),
        "workspace_id": previous.workspace_id.as_str(),
        "worktree_id": previous.worktree_id.as_str(),
        "status": "deleted",
        "revision": signed(revision, "Agent Delete revision").map_err(SandboxStoreError::Corrupt)?,
        "op_lease": record_bson(lease).map_err(SandboxStoreError::Corrupt)?,
    }, finality]};
    let mut session = store
        .client
        .start_session()
        .snapshot(true)
        .snapshot_time(operation_time)
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
    let row = store
        .agents
        .find_one(filter)
        .read_concern(ReadConcern::snapshot())
        .session(&mut session)
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
    let Some(row) = row else {
        return Ok(false);
    };
    if !has_settled_agent_delete(&row, &read_agent(&row)?) {
        return Ok(false);
    }
    history
        .verify(store.logs(), &mut session)
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
    Ok(true)
}

// formal: no decision — Supply this store's records and decoders.
pub(super) async fn load_control_snapshot(
    store: &MongoSandboxStore,
    target: &AgentControlTarget,
    session: &mut mongodb::ClientSession,
    snapshot_read: bool,
) -> Result<ControlSnapshot, LineageError> {
    snapshot::load_control_snapshot(store.core(), READERS, target, session, snapshot_read).await
}

// formal: no decision — Supply this store's records and decoders for a row that the caller has read.
pub(super) async fn control_snapshot_from_row(
    store: &MongoSandboxStore,
    target: &AgentControlTarget,
    session: &mut mongodb::ClientSession,
    snapshot_read: bool,
    document: Document,
    agent: Agent,
) -> Result<ControlSnapshot, LineageError> {
    snapshot::control_snapshot_from_row(
        store.core(),
        READERS,
        target,
        session,
        snapshot_read,
        document,
        agent,
    )
    .await
}

// formal: no decision — Hold the parents of a control that is under way.
pub(super) async fn fence_control_lineage(
    store: &MongoSandboxStore,
    snapshot: &ControlSnapshot,
    operation_id: &str,
    session: &mut mongodb::ClientSession,
) -> Result<(), LineageError> {
    let purpose = FencePurpose::Control;
    fence_lineage(store.core(), snapshot, operation_id, purpose, session).await
}

// formal: no decision — Hold the parents of a control that this member claims.
pub(super) async fn fence_control_claim_lineage(
    store: &MongoSandboxStore,
    snapshot: &ControlSnapshot,
    operation_id: &str,
    session: &mut mongodb::ClientSession,
) -> Result<(), LineageError> {
    let purpose = FencePurpose::Claim;
    fence_lineage(store.core(), snapshot, operation_id, purpose, session).await
}

// formal: no decision — Hold the parents of a restart.
pub(super) async fn fence_restart_lineage(
    store: &MongoSandboxStore,
    snapshot: &ControlSnapshot,
    operation_id: &str,
    session: &mut mongodb::ClientSession,
) -> Result<(), LineageError> {
    let purpose = FencePurpose::Restart;
    fence_lineage(store.core(), snapshot, operation_id, purpose, session).await
}

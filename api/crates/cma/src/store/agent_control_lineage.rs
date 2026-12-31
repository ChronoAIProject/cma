//! Snapshot loading and write-conflict fencing for agent control lineage.

use cma_core_store::agent_control_lineage::{check_parents, check_target, runs_stop};
pub(in crate::store) use cma_core_store::agent_control_lineage::{
    has_settled_agent_delete, settled_startup_authority,
};
use cma_core_store::restart_ready_custody::{
    retained_runtime_binding_matches, retained_runtime_home_matches, RetainedRuntime,
};
use layer2_core::sandbox::store::{
    AgentControlStoreError, AgentControlTarget, AgentRuntimeLineage, SandboxStoreError,
};
use layer2_core::sandbox::{lifecycle::ActiveOpLease, Agent, Sandbox, Workspace, Worktree};
use mongodb::bson::{doc, Document};
use mongodb::options::ReadConcern;

use super::agent_control_receipt::{read_control_receipts, StoredControlReceipts};
use super::agent_control_transaction::undispatched::workspace_permits_stop;
use super::agents::read_agent;
use super::sandbox_mongo::{record_bson, signed, MongoSandboxStore, DOCUMENT_SCHEMA_VERSION};
use super::sandboxes::read_sandbox;
use super::work_claim_authority::without_ledger_maintenance;
use super::workspaces::read_workspace;
use super::worktrees::read_worktree;

const CONTROL_MARKER_FIELD: &str = "last_agent_control_operation";

// formal: core — Match the retained runtime before asking the attachment codec for its Home identity. | restart_ready_custody::retained_runtime_binding_matches, restart_ready_custody::retained_runtime_home_matches
pub(super) fn matches_retained_runtime(sandbox: &Sandbox, retained: &AgentRuntimeLineage) -> bool {
    let binding = sandbox.runtime.as_ref();
    retained_runtime_binding_matches(
        RetainedRuntime {
            sandbox: retained.sandbox_id.as_str(),
            generation: retained.generation,
            boot: &retained.boot_id,
        },
        sandbox.id.as_str(),
        binding.and_then(|binding| binding.provision_generation),
        binding.and_then(|binding| binding.boot_id.as_deref()),
    ) && retained_runtime_home_matches(
        &retained.home_identity,
        sandbox
            .lifecycle
            .home
            .as_ref()
            .and_then(|home| home.attachment())
            .and_then(|home| home.identity().ok())
            .as_deref(),
    )
}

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
        .verify(store, &mut session)
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
    Ok(true)
}

#[derive(Debug)]
pub(super) enum LineageError {
    Domain(AgentControlStoreError),
    ReceiptCorrupt(String),
    Driver(mongodb::error::Error),
}

pub(super) struct ControlSnapshot {
    pub(super) row: mongodb::bson::Document,
    pub(super) agent: Agent,
    pub(super) receipts: StoredControlReceipts,
    pub(super) worktree: Worktree,
    pub(super) workspace: Workspace,
    pub(super) sandbox: Sandbox,
}

pub(super) async fn load_control_snapshot(
    store: &MongoSandboxStore,
    target: &AgentControlTarget,
    session: &mut mongodb::ClientSession,
    snapshot_read: bool,
) -> Result<ControlSnapshot, LineageError> {
    let find = store
        .agents
        .find_one(doc! { "_id": target.agent_id.as_str() });
    let find = if snapshot_read {
        find.read_concern(ReadConcern::snapshot())
    } else {
        find
    };
    let document = find
        .session(&mut *session)
        .await
        .map_err(LineageError::Driver)?
        .ok_or(LineageError::Domain(AgentControlStoreError::NotFound))?;
    let agent = read_agent(&document)
        .map_err(store_error)
        .map_err(LineageError::Domain)?;
    control_snapshot_from_row(store, target, session, snapshot_read, document, agent).await
}

pub(super) async fn control_snapshot_from_row(
    store: &MongoSandboxStore,
    target: &AgentControlTarget,
    session: &mut mongodb::ClientSession,
    snapshot_read: bool,
    document: Document,
    agent: Agent,
) -> Result<ControlSnapshot, LineageError> {
    check_target(&agent, target).map_err(LineageError::Domain)?;
    let receipts = read_control_receipts(&document, &agent).map_err(|error| match error {
        AgentControlStoreError::Corrupt(detail) => LineageError::ReceiptCorrupt(detail),
        other => LineageError::Domain(other),
    })?;
    let (worktree, workspace, sandbox) =
        load_lineage(store, &agent, session, snapshot_read).await?;
    Ok(ControlSnapshot {
        row: document,
        agent,
        receipts,
        worktree,
        workspace,
        sandbox,
    })
}

async fn load_lineage(
    store: &MongoSandboxStore,
    agent: &Agent,
    session: &mut mongodb::ClientSession,
    snapshot_read: bool,
) -> Result<(Worktree, Workspace, Sandbox), LineageError> {
    let find = store
        .worktrees
        .find_one(doc! { "_id": agent.worktree_id.as_str() });
    let find = if snapshot_read {
        find.read_concern(ReadConcern::snapshot())
    } else {
        find
    };
    let worktree = find
        .session(&mut *session)
        .await
        .map_err(LineageError::Driver)?
        .as_ref()
        .map(read_worktree)
        .transpose()
        .map_err(store_error)
        .map_err(LineageError::Domain)?
        .ok_or_else(|| corrupt("agent worktree is missing"))?;

    let find = store
        .workspaces
        .find_one(doc! { "_id": agent.workspace_id.as_str() });
    let find = if snapshot_read {
        find.read_concern(ReadConcern::snapshot())
    } else {
        find
    };
    let workspace = find
        .session(&mut *session)
        .await
        .map_err(LineageError::Driver)?
        .as_ref()
        .map(read_workspace)
        .transpose()
        .map_err(store_error)
        .map_err(LineageError::Domain)?
        .ok_or_else(|| corrupt("agent workspace is missing"))?;

    let find = store
        .sandboxes
        .find_one(doc! { "_id": agent.sandbox_id.as_str() });
    let find = if snapshot_read {
        find.read_concern(ReadConcern::snapshot())
    } else {
        find
    };
    let sandbox = find
        .session(session)
        .await
        .map_err(LineageError::Driver)?
        .as_ref()
        .map(read_sandbox)
        .transpose()
        .map_err(store_error)
        .map_err(LineageError::Domain)?
        .ok_or_else(|| corrupt("agent sandbox is missing"))?;

    check_parents(agent, &worktree, &workspace, &sandbox).map_err(LineageError::Domain)?;
    Ok((worktree, workspace, sandbox))
}

pub(super) async fn fence_control_lineage(
    store: &MongoSandboxStore,
    snapshot: &ControlSnapshot,
    operation_id: &str,
    session: &mut mongodb::ClientSession,
) -> Result<(), LineageError> {
    fence_lineage(store, snapshot, operation_id, session, false, false).await
}

pub(super) async fn fence_control_claim_lineage(
    store: &MongoSandboxStore,
    snapshot: &ControlSnapshot,
    operation_id: &str,
    session: &mut mongodb::ClientSession,
) -> Result<(), LineageError> {
    fence_lineage(store, snapshot, operation_id, session, false, true).await
}

pub(super) async fn fence_restart_lineage(
    store: &MongoSandboxStore,
    snapshot: &ControlSnapshot,
    operation_id: &str,
    session: &mut mongodb::ClientSession,
) -> Result<(), LineageError> {
    fence_lineage(store, snapshot, operation_id, session, true, false).await
}

async fn fence_lineage(
    store: &MongoSandboxStore,
    snapshot: &ControlSnapshot,
    operation_id: &str,
    session: &mut mongodb::ClientSession,
    requires_active_parent: bool,
    local_claim: bool,
) -> Result<(), LineageError> {
    let stopping = runs_stop(&snapshot.agent, operation_id);
    if stopping && !workspace_permits_stop(snapshot, local_claim) {
        return Err(LineageError::Domain(AgentControlStoreError::Conflict));
    }
    let mutation = lineage_write(operation_id);
    let worktree_revision = signed(snapshot.worktree.revision, "worktree revision")
        .map_err(|_| LineageError::Domain(AgentControlStoreError::Conflict))?;
    let result = store
        .worktrees
        .update_one(
            doc! {
                "_id": snapshot.worktree.id.as_str(),
                "document_schema_version": DOCUMENT_SCHEMA_VERSION,
                "revision": worktree_revision,
                "workspace_id": snapshot.agent.workspace_id.as_str(),
                "sandbox_id": snapshot.agent.sandbox_id.as_str(),
                "owner": snapshot.agent.owner.as_str(),
                "record.agent_id": snapshot.agent.id.as_str(),
            },
            mutation.clone(),
        )
        .session(&mut *session)
        .await
        .map_err(LineageError::Driver)?;
    require_match(result.matched_count)?;

    let workspace_revision = signed(snapshot.workspace.revision, "workspace revision")
        .map_err(|_| LineageError::Domain(AgentControlStoreError::Conflict))?;
    let mut workspace_filter = doc! {
        "_id": snapshot.workspace.id.as_str(),
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "revision": workspace_revision,
        "sandbox_id": snapshot.agent.sandbox_id.as_str(),
        "owner": snapshot.agent.owner.as_str(),
    };
    if stopping {
        workspace_filter.insert("status", snapshot.workspace.status.as_str());
    }
    let workspace_filter = active_parent_filter(workspace_filter, requires_active_parent);
    let result = store
        .workspaces
        .update_one(workspace_filter, mutation.clone())
        .session(&mut *session)
        .await
        .map_err(LineageError::Driver)?;
    require_match(result.matched_count)?;

    let sandbox_revision = signed(snapshot.sandbox.revision, "sandbox revision")
        .map_err(|_| LineageError::Domain(AgentControlStoreError::Conflict))?;
    let mut sandbox_filter = active_parent_filter(
        doc! {
            "_id": snapshot.sandbox.id.as_str(),
            "document_schema_version": DOCUMENT_SCHEMA_VERSION,
            "revision": sandbox_revision,
            "owner": snapshot.agent.owner.as_str(),
        },
        requires_active_parent,
    );
    if requires_active_parent {
        sandbox_filter.insert(
            super::native_retirement_action::FIELD,
            doc! {"$exists": false},
        );
    }
    let result = store
        .sandboxes
        .update_one(without_ledger_maintenance(sandbox_filter), mutation)
        .session(session)
        .await
        .map_err(LineageError::Driver)?;
    require_match(result.matched_count)
}

fn lineage_write(operation_id: &str) -> mongodb::bson::Document {
    // Replaying the same marker must still take a write conflict with a parent
    // transition that changes the snapshot's revision or lineage.
    doc! {
        "$set": { CONTROL_MARKER_FIELD: operation_id },
        "$inc": { "agent_control_write_sequence": 1i64 },
    }
}

fn active_parent_filter(
    mut filter: mongodb::bson::Document,
    required: bool,
) -> mongodb::bson::Document {
    if required {
        filter.insert("channel_reuse_cleanup_execution", doc! {"$exists": false});
        filter.insert(
            "owned_workspace_cleanup_admission_v1",
            doc! {"$exists": false},
        );
    }
    crate::store::work_schema::query(filter)
}

fn require_match(matched: u64) -> Result<(), LineageError> {
    if matched == 1 {
        Ok(())
    } else {
        Err(LineageError::Domain(AgentControlStoreError::Conflict))
    }
}

fn corrupt(detail: &str) -> LineageError {
    LineageError::Domain(AgentControlStoreError::Corrupt(detail.into()))
}

fn store_error(error: SandboxStoreError) -> AgentControlStoreError {
    match error {
        SandboxStoreError::NotFound => AgentControlStoreError::NotFound,
        SandboxStoreError::Corrupt(detail) => AgentControlStoreError::Corrupt(detail),
        other => AgentControlStoreError::Unavailable(other.to_string()),
    }
}

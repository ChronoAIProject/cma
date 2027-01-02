//! Snapshot loading and write-conflict fencing for agent control lineage.

use cma_core_store::restart_ready_custody::{
    retained_runtime_home_matches, retained_runtime_matches, RetainedRuntime,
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

#[path = "agent_control_claim_lineage.rs"]
mod claimed;

const CONTROL_MARKER_FIELD: &str = "last_agent_control_operation";

// formal: blocked — Match the retained runtime before asking the attachment codec for its Home identity. | attachment codec | Core Store proves retained_runtime_matches and retained_runtime_home_matches. This function reads the binding and calls the codec only after the first match. | store::sandbox_mongo_integration_tests::agent_transaction_tests::control_restart_tests::owner_restart_dispatch_is_durable_and_cannot_be_retargeted
pub(super) fn matches_retained_runtime(sandbox: &Sandbox, retained: &AgentRuntimeLineage) -> bool {
    let binding = sandbox.runtime.as_ref();
    retained_runtime_matches(
        RetainedRuntime {
            sandbox: retained.sandbox_id.as_str(),
            generation: retained.generation,
            boot: &retained.boot_id,
        },
        sandbox.id.as_str(),
        binding.and_then(|binding| binding.provision_generation),
        binding.and_then(|binding| binding.boot_id.as_deref()),
        || {
            retained_runtime_home_matches(
                &retained.home_identity,
                sandbox
                    .lifecycle
                    .home
                    .as_ref()
                    .and_then(|home| home.attachment())
                    .and_then(|home| home.identity().ok())
                    .as_deref(),
            )
        },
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
    use cma_core_store::delete_publication::terminal_receipt::{
        delete_readback_frame, DeleteReadback, DeleteReceiptIdentity,
    };

    let frame = match delete_readback_frame(
        previous.revision,
        DeleteReceiptIdentity {
            agent: previous.id.as_str(),
            owner: previous.owner.as_str(),
            sandbox: previous.sandbox_id.as_str(),
            workspace: previous.workspace_id.as_str(),
            worktree: previous.worktree_id.as_str(),
        },
        lease,
        finality,
    ) {
        DeleteReadback::RevisionExhausted => return Err(SandboxStoreError::Conflict),
        DeleteReadback::RevisionOutsideBson => {
            return Err(SandboxStoreError::Corrupt(
                "Agent Delete revision exceeds the BSON integer range".into(),
            ))
        }
        DeleteReadback::Read(frame) => frame,
    };
    let filter = doc! {"$and": [doc! {
        "_id": frame.subject.agent,
        "owner": frame.subject.owner,
        "sandbox_id": frame.subject.sandbox,
        "workspace_id": frame.subject.workspace,
        "worktree_id": frame.subject.worktree,
        "status": frame.status.as_str(),
        "revision": frame.revision,
        "op_lease": record_bson(frame.lease).map_err(SandboxStoreError::Corrupt)?,
    }, frame.finality]};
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
    if !super::agent_control_transaction::delete::claimed_delete_receipt_matches(
        &row, &read_agent(&row)?,
    ) {
        return Ok(false);
    }
    history
        .verify(store, &mut session)
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
    Ok(true)
}

/// Validate standalone Delete finality from the same snapshot as the Agent.
pub(in crate::store) fn has_settled_agent_delete(
    row: &mongodb::bson::Document,
    agent: &Agent,
) -> bool {
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
    use layer2_core::sandbox::AgentStatus;
    use layer3_adapter::wire::v4::PurgeAgentSlotResponse;

    if agent.status != AgentStatus::Deleted
        || agent
            .deleted_at
            .as_deref()
            .and_then(layer2_core::seconds_from_rfc3339)
            .is_none()
        || row.get_str("_id").ok() != Some(agent.id.as_str())
        || row.get_str("owner").ok() != Some(agent.owner.as_str())
        || row.get_str("sandbox_id").ok() != Some(agent.sandbox_id.as_str())
        || row.get_str("workspace_id").ok() != Some(agent.workspace_id.as_str())
        || row.get_str("worktree_id").ok() != Some(agent.worktree_id.as_str())
    {
        return false;
    }
    let Some(lease) = row.get_document("op_lease").ok().and_then(|lease| {
        mongodb::bson::deserialize_from_document::<ActiveOpLease>(lease.clone()).ok()
    }) else {
        return false;
    };
    let (Ok(settled), Ok(proof)) = (
        row.get_document("agent_settled_operation"),
        row.get_document("agent_delete_finality"),
    ) else {
        return false;
    };
    let (Ok(fence), Ok(revision)) = (i64::try_from(lease.op_fence), i64::try_from(agent.revision))
    else {
        return false;
    };
    if lease.op_kind != MajorOpKind::DeleteAgent
        || lease.phase != OpExecPhase::Executing
        || lease.op_id.is_empty()
        || lease.originating_fence() == 0
        || lease.originating_fence() > lease.op_fence
        || row.get_i64("revision").ok() != Some(revision)
        || settled.get_str("operation_id").ok() != Some(lease.op_id.as_str())
        || settled.get_i64("op_fence").ok() != Some(fence)
        || settled.get_i64("observation_generation").ok() != Some(revision)
    {
        return false;
    }
    if proof.get_str("kind").ok() == Some("undispatched") {
        return proof.len() == 1
            && super::agent_control_transaction::undispatched::no_open_record(row, agent);
    }
    if proof.get_str("kind").ok() == Some("offline") {
        return proof.len() == 2 && proof.get_i64("sandbox_fence").is_ok_and(|fence| fence > 0);
    }
    mongodb::bson::deserialize_from_document::<PurgeAgentSlotResponse>(proof.clone()).is_ok_and(
        |reply| {
            reply.authority_fence == lease.op_fence
                && reply.receipt.slot.as_str() == agent.id.as_str()
                && reply.receipt.rt_op_id
                    == lease
                        .effect_keys(agent.id.as_str())
                        .supervisor_operation_key("purge_agent_slot")
                        .as_str()
        },
    )
}

/// Recover the receiver's higher fence after C3 has cleared the startup lease.
pub(super) fn settled_startup_authority(
    row: &mongodb::bson::Document,
    previous_fence: u64,
) -> Result<Option<u64>, AgentControlStoreError> {
    let Some(reservation) = row
        .get_document("startup_failure_receipt")
        .ok()
        .and_then(|witness| witness.get_document("reservation").ok())
    else {
        return Ok(None);
    };
    let write_fence =
        signed(previous_fence, "settled startup fence").map_err(AgentControlStoreError::Corrupt)?;
    if reservation.get_i64("write_fence").ok() != Some(write_fence) {
        return Ok(None);
    }
    let settled = row
        .get_document("agent_settled_operation")
        .map_err(|_| AgentControlStoreError::Conflict)?;
    let operation = reservation
        .get_str("operation_id")
        .map_err(|_| AgentControlStoreError::Conflict)?;
    if settled.get_str("operation_id").ok() != Some(operation)
        || settled.get_i64("op_fence").ok() != Some(write_fence)
    {
        return Err(AgentControlStoreError::Conflict);
    }
    let authority = reservation
        .get_i64("authority_fence")
        .ok()
        .and_then(|value| u64::try_from(value).ok())
        .ok_or(AgentControlStoreError::Conflict)?;
    Ok(Some(authority))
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
    validate_target(&agent, target)?;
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

fn validate_target(agent: &Agent, target: &AgentControlTarget) -> Result<(), LineageError> {
    if agent.id != target.agent_id {
        return Err(corrupt("agent storage identity does not match its key"));
    }
    if agent.owner != target.owner {
        return Err(LineageError::Domain(AgentControlStoreError::NotFound));
    }
    if agent.revision == 0 || agent.work.next_fence == 0 {
        return Err(corrupt("agent revision or work fence is invalid"));
    }
    if agent.worktree_id != target.worktree_id
        || agent.workspace_id != target.workspace_id
        || agent.sandbox_id != target.sandbox_id
    {
        return Err(LineageError::Domain(AgentControlStoreError::Conflict));
    }
    Ok(())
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

    if worktree.id != agent.worktree_id
        || worktree.agent_id.as_ref() != Some(&agent.id)
        || worktree.workspace_id != agent.workspace_id
        || worktree.sandbox_id != agent.sandbox_id
        || worktree.owner != agent.owner
        || workspace.id != agent.workspace_id
        || workspace.sandbox_id != agent.sandbox_id
        || workspace.owner != agent.owner
        || sandbox.id != agent.sandbox_id
        || sandbox.owner != agent.owner
    {
        return Err(corrupt("agent lineage does not match its parents"));
    }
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
    claimed::fence_numbered_lineage(
        store,
        snapshot,
        operation_id,
        session,
        claimed::NumberedLineage::Claim,
    )
    .await
}

pub(super) async fn fence_claimed_control_lineage(
    store: &MongoSandboxStore,
    snapshot: &ControlSnapshot,
    operation_id: &str,
    session: &mut mongodb::ClientSession,
) -> Result<(), LineageError> {
    claimed::fence_numbered_lineage(
        store,
        snapshot,
        operation_id,
        session,
        claimed::NumberedLineage::Claimed,
    )
    .await
}

pub(super) async fn fence_claimed_restart_lineage(
    store: &MongoSandboxStore,
    snapshot: &ControlSnapshot,
    operation_id: &str,
    session: &mut mongodb::ClientSession,
) -> Result<(), LineageError> {
    claimed::fence_numbered_lineage(
        store,
        snapshot,
        operation_id,
        session,
        claimed::NumberedLineage::RestartWithActiveParents,
    )
    .await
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
    let stopping = snapshot.agent.operation_lease().is_some_and(|lease| {
        lease.op_kind == layer2_core::sandbox::lifecycle::MajorOpKind::StopAgent
            && lease.op_id == operation_id
    });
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

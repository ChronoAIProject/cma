//! A fresh observed hierarchy must still be live at the atomic Ready publication.
use super::persistence::read_startup_witness;
use super::prepared_replay::{fenced_out, READY_WITNESS};
use super::*;
use crate::store::agent_log_segments::admission::first_message;
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::store::{
    AgentStartupClaim, AgentStartupPublication as StartupOutcome, AgentStartupReady,
};

use cma_am_mongo_primitives::guarded::{
    transition_with_fence_where, GuardedWriteError, TransitionOutcome,
};
use cma_core_store::operation_rules::startup_ready_record_rules::{
    startup_parents_match, StartupParentScope, StartupParents,
};
use layer2_core::sandbox::store::PreparedAgentOpenContext;
use layer2_core::sandbox::{
    RuntimeBinding, Sandbox, SandboxHome, SandboxStatus, Workspace, WorkspaceStatus, WorktreeStatus,
};

mod title_history;

pub(in crate::store) struct StartupHierarchy {
    pub sandbox: Sandbox,
    pub sandbox_fence: Option<u64>,
    pub workspace: Workspace,
    pub workspace_fence: Option<u64>,
    pub worktree: Worktree,
}

pub(in crate::store) async fn startup_hierarchy(
    store: &MongoSandboxStore,
    agent: &Agent,
    session: &mut mongodb::ClientSession,
) -> Result<Option<StartupHierarchy>, GuardedWriteError> {
    Ok(read_startup_hierarchy(store, agent, session)
        .await?
        .filter(|hierarchy| {
            hierarchy.workspace.owner == hierarchy.sandbox.owner
                && hierarchy.workspace.resolved_commit.is_some()
        }))
}

/// Load the hierarchy while allowing the failure writer to examine a foreign Workspace.
pub(in crate::store) async fn read_startup_hierarchy(
    store: &MongoSandboxStore,
    agent: &Agent,
    session: &mut mongodb::ClientSession,
) -> Result<Option<StartupHierarchy>, GuardedWriteError> {
    let sandbox = store
        .sandboxes
        .find_one(doc! {"_id": agent.sandbox_id.as_str()})
        .session(&mut *session)
        .await?
        .map(|row| {
            Ok::<_, GuardedWriteError>((
                super::super::sandboxes::read_sandbox(&row).map_err(invalid)?,
                parent_fence(&row)?,
            ))
        })
        .transpose()?;
    let workspace = store
        .workspaces
        .find_one(doc! {"_id": agent.workspace_id.as_str()})
        .session(&mut *session)
        .await?
        .map(|row| {
            Ok::<_, GuardedWriteError>((
                super::super::workspaces::read_workspace(&row).map_err(invalid)?,
                parent_fence(&row)?,
            ))
        })
        .transpose()?;
    let worktree = store
        .worktrees
        .find_one(doc! {"_id": agent.worktree_id.as_str()})
        .session(&mut *session)
        .await?
        .map(|row| super::super::worktrees::read_worktree(&row))
        .transpose()
        .map_err(invalid)?;
    let (Some((sandbox, sandbox_fence)), Some((workspace, workspace_fence)), Some(worktree)) =
        (sandbox, workspace, worktree)
    else {
        return Ok(None);
    };
    if sandbox.status != SandboxStatus::Active
        || sandbox.runtime.is_none()
        || workspace.status != WorkspaceStatus::Ready
        || !matches!(
            worktree.status,
            WorktreeStatus::Creating | WorktreeStatus::Ready
        )
        || worktree.agent_id.as_ref() != Some(&agent.id)
        || agent.owner != sandbox.owner
        || worktree.owner != sandbox.owner
        || workspace.sandbox_id != sandbox.id
        || worktree.sandbox_id != sandbox.id
        || worktree.workspace_id != workspace.id
    {
        return Ok(None);
    }
    Ok(Some(StartupHierarchy {
        sandbox,
        sandbox_fence,
        workspace,
        workspace_fence,
        worktree,
    }))
}

/// Serialize startup with Pausing, child removal, and cleanup admission in the
/// same transaction as the Agent fence transition.
pub(in crate::store) async fn pin_startup_hierarchy(
    store: &MongoSandboxStore,
    hierarchy: &StartupHierarchy,
    session: &mut mongodb::ClientSession,
) -> Result<bool, GuardedWriteError> {
    let StartupHierarchy {
        sandbox,
        sandbox_fence,
        workspace,
        workspace_fence,
        worktree,
    } = hierarchy;
    for (collection, id, owner, status, revision, fence) in [
        (
            &store.sandboxes,
            sandbox.id.as_str(),
            sandbox.owner.as_str(),
            "active",
            sandbox.revision,
            *sandbox_fence,
        ),
        (
            &store.workspaces,
            workspace.id.as_str(),
            workspace.owner.as_str(),
            "ready",
            workspace.revision,
            *workspace_fence,
        ),
        (
            &store.worktrees,
            worktree.id.as_str(),
            worktree.owner.as_str(),
            worktree.status.name(),
            worktree.revision,
            None,
        ),
    ] {
        let written = collection
            .update_one(
                doc! {
                    "_id": id,
                    "owner": owner,
                    "status": status,
                    "revision": i64::try_from(revision).map_err(invalid)?,
                    "op_lease.op_fence": record_bson(&fence).map_err(invalid)?,
                    "owned_workspace_cleanup_admission_v1": {"$exists": false},
                    "channel_reuse_cleanup_execution": {"$exists": false},
                    "ledger_maintenance": {"$exists": false},
                },
                doc! {"$inc": {"agent_startup_publication_fence": 1_i64}},
            )
            .session(&mut *session)
            .await?;
        if written.matched_count != 1 {
            return Ok(false);
        }
    }
    Ok(true)
}

pub(super) fn parent_fence(row: &Document) -> Result<Option<u64>, GuardedWriteError> {
    let lease = match row.get("op_lease") {
        None | Some(Bson::Null) => return Ok(None),
        Some(Bson::Document(lease)) => lease,
        Some(_) => return Err(invalid("invalid parent lifecycle lease")),
    };
    let fence = lease
        .get_i64("op_fence")
        .or_else(|_| lease.get_i32("op_fence").map(i64::from))
        .map_err(invalid)?;
    Ok(Some(u64::try_from(fence).map_err(invalid)?))
}

fn invalid(error: impl std::fmt::Display) -> GuardedWriteError {
    GuardedWriteError::Invalid(error.to_string())
}

pub(super) async fn proof_revision(
    store: &MongoSandboxStore,
    current: &Agent,
    observed: &PreparedAgentOpenContext,
    session: &mut mongodb::ClientSession,
) -> Result<u64, ApplyError> {
    super::super::native_prepared::open_ready_proof_revision(
        store,
        current,
        &observed.sandbox,
        &observed.workspace,
        &observed.worktree,
        session,
    )
    .await
    .map_err(ApplyError::Domain)?
    .ok_or(ApplyError::PreparedIneligible)
}

pub(super) async fn fence(
    store: &MongoSandboxStore,
    agent: &Agent,
    tree: &Worktree,
    observed: &PreparedAgentOpenContext,
    revision: u64,
    session: &mut mongodb::ClientSession,
) -> Result<(), ApplyError> {
    let sandbox = store
        .sandboxes
        .find_one(doc! {"_id": agent.sandbox_id.as_str()})
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?
        .as_ref()
        .map(super::super::sandboxes::read_sandbox)
        .transpose()
        .map_err(ApplyError::Domain)?
        .ok_or(ApplyError::Domain(SandboxStoreError::NotFound))?;
    let workspace = store
        .workspaces
        .find_one(doc! {"_id": agent.workspace_id.as_str()})
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?
        .as_ref()
        .map(super::super::workspaces::read_workspace)
        .transpose()
        .map_err(ApplyError::Domain)?
        .ok_or(ApplyError::Domain(SandboxStoreError::NotFound))?;
    if !layer2_core::sandbox::store::sandbox_content_matches(Some(&sandbox), &observed.sandbox)
        || !layer2_core::sandbox::store::workspace_content_matches(
            Some(&workspace),
            &observed.workspace,
        )
        || tree != &observed.worktree
    {
        return Err(ApplyError::Domain(SandboxStoreError::Conflict));
    }
    // The proof read and these exact parent observations share this transaction.
    // A concurrent preparation/parent write must still conflict with its fence.
    for (collection, id, revision) in [
        (&store.sandboxes, sandbox.id.as_str(), sandbox.revision),
        (&store.workspaces, workspace.id.as_str(), workspace.revision),
        (&store.worktrees, tree.id.as_str(), tree.revision),
        (&store.native_prepared, sandbox.id.as_str(), revision),
    ] {
        let written = collection.update_one(crate::store::work_schema::for_collection(collection, doc! {
            "_id": id, "document_schema_version": DOCUMENT_SCHEMA_VERSION,
            "revision": signed(revision, "prepared Open parent revision").map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))?,
            "owned_workspace_cleanup_admission_v1": {"$exists": false},
            "channel_reuse_cleanup_execution": {"$exists": false},
        }), doc! {"$inc": {"agent_prepared_open_ready_fence": 1_i64}})
            .session(&mut *session).await.map_err(ApplyError::Driver)?;
        if written.matched_count != 1 {
            return Err(ApplyError::Domain(SandboxStoreError::Conflict));
        }
    }
    Ok(())
}

pub(super) async fn settle_startup_lease(
    store: &MongoSandboxStore,
    current: &Agent,
    session: &mut mongodb::ClientSession,
) -> Result<(), ApplyError> {
    let conflict = || ApplyError::Domain(SandboxStoreError::Conflict);
    let lease = current.operation_lease().ok_or_else(conflict)?;
    let outcome = transition_with_fence_where(
        &store.agents,
        session,
        current.id.as_str(),
        lease.op_fence,
        "ready",
        doc! {"op_lease.op_id": &lease.op_id},
        doc! {"$unset": {
            "op_lease.op_id": "", "op_lease.op_kind": "", "op_lease.admitted_fence": "",
            "op_lease.owner_member": "", "op_lease.phase": "",
            "op_lease.lease_until_ms": "", "op_lease.deadline_at_ms": "",
        }},
    )
    .await
    .map_err(|error| match error {
        GuardedWriteError::Mongo(error) => ApplyError::Driver(error),
        GuardedWriteError::Invalid(message) => {
            ApplyError::Domain(SandboxStoreError::Corrupt(message))
        }
    })?;
    match outcome {
        TransitionOutcome::Applied => Ok(()),
        TransitionOutcome::Superseded | TransitionOutcome::StaleFence => Err(conflict()),
    }
}

pub(in crate::store) struct StartupSnapshot {
    pub row: Document,
    pub current: Agent,
    pub hierarchy: StartupHierarchy,
}

pub(in crate::store) enum StartupSource {
    Fresh(Box<StartupSnapshot>),
    Refused(StartupOutcome),
}

pub(in crate::store) async fn verify_startup_source(
    store: &MongoSandboxStore,
    claim: &AgentStartupClaim,
    proof: &AgentStartupReady,
    session: &mut mongodb::ClientSession,
) -> Result<StartupSource, GuardedWriteError> {
    if let Some(outcome) = fenced_out(store, claim, session).await? {
        return Ok(StartupSource::Refused(outcome));
    }
    let Some(row) = store
        .agents
        .find_one(doc! {"_id": claim.agent.id.as_str()})
        .session(&mut *session)
        .await?
    else {
        return Ok(StartupSource::Refused(StartupOutcome::Superseded));
    };
    let current = read_agent(&row).map_err(invalid)?;
    if row.contains_key(READY_WITNESS) {
        return read_startup_witness(store, claim, proof, &current, &row, session)
            .await
            .map(StartupSource::Refused);
    }
    let now_filter = doc! {
        "_id": claim.agent.id.as_str(),
        "revision": i64::try_from(current.revision).map_err(invalid)?,
        "status": "starting",
        "channel_reuse_cleanup_execution": {"$exists": false},
        "channel_history_seal": {"$exists": false},
        "$expr": {"$and": [
            {"$lt": [{"$toLong": "$$NOW"}, "$op_lease.lease_until_ms"]},
            {"$lt": [{"$toLong": "$$NOW"}, "$op_lease.deadline_at_ms"]},
        ]},
    };
    // Numbered operation custody permits renewals independently of Agent writes.
    if current.requested_stop_reason.is_some()
        || store
            .agents
            .find_one(now_filter)
            .projection(doc! {"_id": 1})
            .session(&mut *session)
            .await?
            .is_none()
    {
        return Ok(StartupSource::Refused(StartupOutcome::Superseded));
    }
    let persisted: ActiveOpLease = mongodb::bson::deserialize_from_document(
        row.get_document("op_lease").map_err(invalid)?.clone(),
    )
    .map_err(invalid)?;
    if !same_startup_operation(&persisted, &claim.lease)
        || row.get("startup_receiver_epoch")
            != Some(&record_bson(&claim.receiver_epoch).map_err(invalid)?)
    {
        return Ok(StartupSource::Refused(StartupOutcome::Superseded));
    }
    let record_matches = crate::store::agent_log_segments::startup_failure::matches_startup_record(
        &row, &current, claim,
    )
    .map_err(invalid)?
        || Box::pin(title_history::matches(
            store, &row, &current, claim, session,
        ))
        .await?;
    if !record_matches {
        return Ok(StartupSource::Refused(StartupOutcome::Superseded));
    }
    let first = match first_message::command_witness(store, &row, &current, session).await {
        Ok(first) => first,
        Err(GuardedWriteError::Invalid(_)) => {
            return Ok(StartupSource::Refused(StartupOutcome::Unresolved));
        }
        Err(error) => return Err(error),
    };
    if !super::rebuild_parents::fence_startup_receiver(
        store,
        &current.id,
        &persisted.owner_member,
        claim.receiver_epoch,
        session,
    )
    .await?
    {
        return Ok(StartupSource::Refused(StartupOutcome::Superseded));
    }
    let Some(hierarchy) = startup_hierarchy(store, &current, session).await? else {
        return Ok(StartupSource::Refused(StartupOutcome::Superseded));
    };
    if !same_startup_parents(&hierarchy, claim)
        || hierarchy.worktree != claim.worktree
        || !pin_startup_hierarchy(store, &hierarchy, session).await?
        || first.receipt != claim.first_command
        || (first.receipt.is_some() && !first.pending)
        || first.hold != claim.first_command_hold
    {
        return Ok(StartupSource::Refused(StartupOutcome::Superseded));
    }
    Ok(StartupSource::Fresh(Box::new(StartupSnapshot {
        row,
        current,
        hierarchy,
    })))
}

/// Renewal may extend the deadline of the lease, while the admitted effect
/// identity and hard operation deadline remain immutable.
pub(in crate::store) fn same_startup_operation(
    persisted: &ActiveOpLease,
    claimed: &ActiveOpLease,
) -> bool {
    persisted.op_id == claimed.op_id
        && persisted.op_kind == claimed.op_kind
        && persisted.op_fence == claimed.op_fence
        && persisted.originating_fence() == claimed.originating_fence()
        && persisted.owner_member == claimed.owner_member
        && persisted.phase == claimed.phase
        && persisted.deadline_at_ms == claimed.deadline_at_ms
}

pub(in crate::store) fn same_startup_parents(
    hierarchy: &StartupHierarchy,
    claim: &AgentStartupClaim,
) -> bool {
    startup_parent_snapshot_matches(hierarchy, claim, StartupParentScope::Checkout)
}

pub(in crate::store) fn same_startup_parent_identity(
    hierarchy: &StartupHierarchy,
    claim: &AgentStartupClaim,
) -> bool {
    startup_parent_snapshot_matches(hierarchy, claim, StartupParentScope::Identity)
}

// formal: blocked — Compare the exact claimed and current parent records. | Cross-crate RuntimeBinding and SandboxHome equality | The Core Store checks both observed parents with their original typed equality and fences. | store::agent_worker_transaction::prepared_open_ready_tests::c3b_shard_claim_and_ready_replay_preserve_lineage
fn startup_parent_snapshot_matches(
    hierarchy: &StartupHierarchy,
    claim: &AgentStartupClaim,
    scope: StartupParentScope,
) -> bool {
    startup_parents_match(
        startup_parent_witness(
            &hierarchy.sandbox,
            &hierarchy.workspace,
            hierarchy.sandbox_fence,
            hierarchy.workspace_fence,
        ),
        startup_parent_witness(
            &claim.sandbox,
            &claim.workspace,
            claim.sandbox_fence,
            claim.workspace_fence,
        ),
        scope,
        PartialEq::eq,
        PartialEq::eq,
    )
}

// formal: no decision — Borrow the fields and optional records from the same parent snapshot.
fn startup_parent_witness<'a>(
    sandbox: &'a Sandbox,
    workspace: &'a Workspace,
    sandbox_fence: Option<u64>,
    workspace_fence: Option<u64>,
) -> StartupParents<'a, &'a RuntimeBinding, &'a SandboxHome> {
    StartupParents {
        sandbox: sandbox.id.as_str(),
        sandbox_created_at: &sandbox.created_at,
        runtime: sandbox.runtime.as_ref(),
        home: sandbox.lifecycle.home.as_deref(),
        generation_high_water: sandbox.lifecycle.runtime_generation_high_water,
        workspace: workspace.id.as_str(),
        workspace_name: &workspace.name,
        workspace_created_at: &workspace.created_at,
        sandbox_fence,
        workspace_fence,
        commit: workspace.resolved_commit.as_deref(),
    }
}

pub(in crate::store) fn startup_write_filter(
    row: &Document,
    claim: &AgentStartupClaim,
) -> Result<Document, GuardedWriteError> {
    Ok(doc! {
        "_id": claim.agent.id.as_str(),
        "status": "starting",
        "revision": row.get("revision").ok_or_else(|| invalid("missing Agent revision"))?,
        "op_lease": row.get_document("op_lease").map_err(invalid)?,
        "startup_receiver_epoch": record_bson(&claim.receiver_epoch).map_err(invalid)?,
        "$expr": {"$and": [
            {"$lt": [{"$toLong": "$$NOW"}, "$op_lease.lease_until_ms"]},
            {"$lt": [{"$toLong": "$$NOW"}, "$op_lease.deadline_at_ms"]},
        ]},
    })
}

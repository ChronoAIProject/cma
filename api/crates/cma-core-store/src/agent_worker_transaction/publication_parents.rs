//! Hold the parents of an Agent while one of its work steps is published.
use futures_util::future::BoxFuture;
use layer2_core::sandbox::{
    lifecycle::MajorOpKind,
    store::{
        sandbox_content_matches, validate_agent_workspace_binding, workspace_content_matches,
        AgentWorkMutation, AgentWorkPublicationLineage, AgentWorkPublicationParents,
        PreparedAgentOpenContext, SandboxStoreError,
    },
    Agent, AgentLogKind, Sandbox, TypedFailure, Workspace, Worktree,
};
use mongodb::{
    bson::{doc, Bson, Document},
    ClientSession, Collection,
};

use super::{
    publication_step::{
        binds_workspace, numbered_publication, publishes_stop, repeats_workspace_wait,
    },
    skill_result::{refused, rules::stored_parent, unchanged},
    startup_parents::ReadSandbox,
};
use crate::{
    agent_admission_errors::ApplyError,
    agent_capacity_recovery::source::rules::single_anchor,
    agent_log_segments::transaction_scope::TransactionScope,
    guarded::{transition_with_fence_where, GuardedWriteError},
    sandbox_storage::signed,
    work_schema::envelope::for_collection,
    workspaces::read_workspace,
    worktrees::rules::cas_matched_one,
    CoreStore, DOCUMENT_SCHEMA_VERSION,
};

pub mod rules;
use rules::{
    lease_settled, may_be_rebuilt, open_parents_unchanged, parent_is_newer, refuses_lineage,
    workspace_owner, JudgedLineage, NamedFailure, RebuiltStep, RefusedStartup, WorkspaceOwner,
};

/// How the parents of a publication were found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FencedParents {
    Held,
    /// A parent has a newer revision. The publication must be rebuilt against it.
    Newer,
}

impl From<AgentWorkPublicationLineage> for JudgedLineage {
    // formal: blocked — Name each lineage of the worker for the rules. | Layer 2 type without a verified export | Every variant keeps its own name and its flag. | publication_parents::each_lineage_keeps_its_name
    fn from(lineage: AgentWorkPublicationLineage) -> Self {
        match lineage {
            AgentWorkPublicationLineage::Authorized => Self::Authorized,
            AgentWorkPublicationLineage::Rejected { workspace_foreign } => {
                Self::Rejected { workspace_foreign }
            }
        }
    }
}

// formal: no decision — Construct the conflict of a parent that is no longer the observed one.
fn conflict() -> ApplyError {
    ApplyError::Domain(SandboxStoreError::Conflict)
}

// formal: core — Set the only log of a refused startup beside the failure that its Agent keeps. | Layer 2 log entry | Another number of logs and every other event name no failure. Also decided by agent_worker_transaction::publication_parents::rules::refuses_lineage. | agent_capacity_recovery::source::rules::single_anchor
fn refused_startup<'a>(agent: &Agent, mutation: &'a AgentWorkMutation) -> RefusedStartup<'a> {
    let logged = single_anchor(&mutation.agent_logs).and_then(|entry| match entry {
        AgentLogKind::InitialPreparationFailed { failure, .. } => Some(failure),
        _ => None,
    });
    RefusedStartup {
        current: agent.status,
        next: mutation.agent.status,
        starts: numbered_publication(agent, mutation, MajorOpKind::StartAgent),
        debts: agent.work.cleanup_debt.len(),
        logged: logged.map(named_failure),
        kept: mutation.agent.failure.as_ref().map(named_failure),
    }
}

// formal: no decision — Borrow both texts of a failure.
fn named_failure(failure: &TypedFailure) -> NamedFailure<'_> {
    NamedFailure {
        class: &failure.class,
        detail: &failure.detail,
    }
}

/// Write to the three parents of a rebuilt publication, so that a later change of a parent conflicts with it.
// formal: core — Hold every parent at its observed revision and owner, or ask for a rebuild. Also decided by agent_worker_transaction::publication_parents::rules::refuses_lineage, agent_worker_transaction::publication_parents::rules::workspace_owner, agent_worker_transaction::publication_parents::rules::parent_is_newer, worktrees::rules::cas_matched_one. | MongoDB driver | Write the Sandbox, the Workspace and the Worktree in this order in the supplied transaction. | agent_worker_transaction::publication_parents::rules::may_be_rebuilt
pub async fn fence_publication_parents(
    store: &CoreStore,
    agent: &Agent,
    tree: &Worktree,
    mutation: &AgentWorkMutation,
    parents: &AgentWorkPublicationParents,
    scope: &mut TransactionScope<'_>,
) -> Result<FencedParents, ApplyError> {
    let own = Bson::String(agent.owner.as_str().to_owned());
    let lineage = JudgedLineage::from(parents.lineage);
    let refuses = refuses_lineage(&refused_startup(agent, mutation));
    let owner = match workspace_owner(lineage, refuses).ok_or_else(conflict)? {
        WorkspaceOwner::Own => own.clone(),
        WorkspaceOwner::Foreign => {
            Bson::Document(doc! {"$type": "string", "$ne": agent.owner.as_str()})
        }
    };
    let rebuilt = may_be_rebuilt(&RebuiltStep {
        lineage,
        base_commit: &tree.base_commit,
        untouched: agent.has_no_runtime_effects(),
        binds: binds_workspace(agent, tree, mutation),
        waits: repeats_workspace_wait(agent, mutation),
        current: agent.status,
        next: mutation.agent.status,
        restarts: numbered_publication(agent, mutation, MajorOpKind::RestartAgent),
    });
    let stops = publishes_stop(agent, mutation);
    for (rows, id, revision, owner, rebuilt) in [
        (
            store.sandboxes(),
            agent.sandbox_id.as_str(),
            parents.sandbox_revision,
            own.clone(),
            rebuilt,
        ),
        (
            store.workspace_rows(),
            agent.workspace_id.as_str(),
            parents.workspace_revision,
            owner,
            rebuilt,
        ),
        (
            store.worktree_rows(),
            agent.worktree_id.as_str(),
            parents.worktree_revision,
            own,
            false,
        ),
    ] {
        let revision = signed(revision, "publication parent revision").map_err(|_| conflict())?;
        let filter = doc! {
            "_id": id, "owner": owner,
            "document_schema_version": DOCUMENT_SCHEMA_VERSION,
            "revision": revision,
            "channel_reuse_cleanup_execution": {"$exists": false},
            "owned_workspace_cleanup_admission_v1": {"$exists": false},
        };
        let mut filter = if stops {
            for_collection(&rows, filter)
        } else {
            filter
        };
        let held = scope
            .update_one(
                &rows,
                filter.clone(),
                doc! {"$inc": {"runtime_writer_claim_fence": 1_i64}},
            )
            .await
            .map_err(ApplyError::Driver)?;
        if cas_matched_one(held.matched_count) {
            continue;
        }
        // Only a newer revision under the same other guards permits a rebuild.
        // The worker must still judge the parents again.
        filter.insert("revision", doc! {"$gt": revision});
        let found = rebuilt
            && scope
                .find_projected(&rows, filter, doc! {"_id": 1})
                .await
                .map_err(ApplyError::Driver)?
                .is_some();
        if parent_is_newer(rebuilt, found) {
            return Ok(FencedParents::Newer);
        }
        return Err(conflict());
    }
    Ok(FencedParents::Held)
}

/// Read one parent in the caller's transaction.
// formal: core — Refuse a missing parent. | MongoDB driver and the row reader of the caller | Read the row by its id on the supplied session. | agent_worker_transaction::skill_result::rules::stored_parent
async fn read_parent<T>(
    rows: &Collection<Document>,
    id: &str,
    read: fn(&Document) -> Result<T, SandboxStoreError>,
    session: &mut ClientSession,
) -> Result<T, ApplyError> {
    let row = rows.find_one(doc! {"_id": id}).session(&mut *session).await;
    let row = row.map_err(ApplyError::Driver)?;
    let row = stored_parent(row).map_err(refused)?;
    read(&row).map_err(ApplyError::Domain)
}

// formal: no decision — Read the Sandbox before the Workspace of this Agent.
async fn read_parents(
    store: &CoreStore,
    agent: &Agent,
    read_sandbox: ReadSandbox,
    session: &mut ClientSession,
) -> Result<(Sandbox, Workspace), ApplyError> {
    let (sandboxes, workspaces) = (store.sandboxes(), store.workspace_rows());
    let sandbox = agent.sandbox_id.as_str();
    let sandbox = read_parent(&sandboxes, sandbox, read_sandbox, session).await?;
    let workspace = agent.workspace_id.as_str();
    let workspace = read_parent(&workspaces, workspace, read_workspace, session).await?;
    Ok((sandbox, workspace))
}

/// Write to one parent at the revision that this transaction read.
// formal: core — Hold the parent only when exactly its row was matched. | MongoDB driver | Count the write in the named field without a revision change. | worktrees::rules::cas_matched_one
async fn hold_parent(
    rows: &Collection<Document>,
    id: &str,
    revision: u64,
    counter: &str,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    let written = rows
        .update_one(
            unchanged(rows, id, revision)?,
            doc! {"$inc": {counter: 1_i64}},
        )
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?;
    if cas_matched_one(written.matched_count) {
        Ok(())
    } else {
        Err(conflict())
    }
}

/// Bind a startup to the Workspace that this transaction read.
// Allocate these parent reads and fences only for the selected validation.
// The publication may otherwise retain both branches while scanning history.
#[inline(never)]
// formal: blocked — Have Layer 2 validate the binding against both parents, then hold them. | Layer 2 validation and MongoDB driver | Decided by worktrees::rules::cas_matched_one for each parent. | publication_parents::a_binding_holds_both_of_its_parents
pub fn fence_workspace_binding<'a>(
    store: &'a CoreStore,
    current: &'a Agent,
    mutation: &'a AgentWorkMutation,
    read_sandbox: ReadSandbox,
    session: &'a mut ClientSession,
) -> BoxFuture<'a, Result<(), ApplyError>> {
    Box::pin(async move {
        let (sandbox, workspace) = read_parents(store, current, read_sandbox, session).await?;
        validate_agent_workspace_binding(current, mutation, &sandbox, &workspace)
            .map_err(ApplyError::Domain)?;
        let counter = "agent_bootstrap_binding_fence";
        for (rows, id, revision) in [
            (store.sandboxes(), sandbox.id.as_str(), sandbox.revision),
            (
                store.workspace_rows(),
                workspace.id.as_str(),
                workspace.revision,
            ),
        ] {
            hold_parent(&rows, id, revision, counter, session).await?;
        }
        Ok(())
    })
}

/// Hold the observed parents and the preparation of an Open. `prepared` names the rows of the preparations.
// formal: core — Publish an observed Open only over the parents that it observed. | Layer 2 comparisons and MongoDB driver | Read both parents, compare them with the Worktree, then hold all four rows in this order. | agent_worker_transaction::publication_parents::rules::open_parents_unchanged
pub async fn fence_prepared_open(
    store: &CoreStore,
    (agent, tree): (&Agent, &Worktree),
    observed: &PreparedAgentOpenContext,
    (prepared, prepared_revision): (&'static str, u64),
    read_sandbox: ReadSandbox,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    let (sandbox, workspace) = read_parents(store, agent, read_sandbox, session).await?;
    if !open_parents_unchanged(
        sandbox_content_matches(Some(&sandbox), &observed.sandbox),
        workspace_content_matches(Some(&workspace), &observed.workspace),
        tree == &observed.worktree,
    ) {
        return Err(conflict());
    }
    // The proof read and these exact parent observations share this transaction.
    // A concurrent preparation or parent write must still conflict with its fence.
    let counter = "agent_prepared_open_ready_fence";
    let (sandbox_id, workspace_id) = (sandbox.id.as_str(), workspace.id.as_str());
    for (rows, id, revision) in [
        (store.sandboxes(), sandbox_id, sandbox.revision),
        (store.workspace_rows(), workspace_id, workspace.revision),
        (store.worktree_rows(), tree.id.as_str(), tree.revision),
        (store.named_rows(prepared), sandbox_id, prepared_revision),
    ] {
        hold_parent(&rows, id, revision, counter, session).await?;
    }
    Ok(())
}

/// Remove the operation of a startup that became ready.
// formal: core — Settle the lease only when the guarded write was applied. | MongoDB driver | Match the fence, the ready status and the operation, then remove the seven fields. | agent_worker_transaction::publication_parents::rules::lease_settled
pub async fn settle_startup_lease(
    store: &CoreStore,
    current: &Agent,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    let lease = current.operation_lease().ok_or_else(conflict)?;
    let outcome = transition_with_fence_where(
        &store.agents(),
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
    .map_err(guard_failure)?;
    if lease_settled(outcome) {
        Ok(())
    } else {
        Err(conflict())
    }
}

// formal: blocked — Keep a driver error, and report a refused document as corrupt. | MongoDB driver error inside the shared error | Each variant keeps its own error. | publication_parents::a_failed_settlement_keeps_its_error
fn guard_failure(error: GuardedWriteError) -> ApplyError {
    match error {
        GuardedWriteError::Mongo(error) => ApplyError::Driver(error),
        GuardedWriteError::Invalid(message) => {
            ApplyError::Domain(SandboxStoreError::Corrupt(message))
        }
    }
}

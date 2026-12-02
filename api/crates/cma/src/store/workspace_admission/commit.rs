//! Retry catalogue and snapshot workspace admissions with the same transaction.
use super::*;
use crate::store::agent_log_segments::transaction_scope::TransactionScope;
use crate::store::workspace_removal::{apply_removal, TombstoneParent};
use crate::store::workspaces::workspace_replacement_fields;
use cma_am_mongo_primitives::guarded::{
    transition_with_fence, GuardedWriteError, TransitionOutcome,
};
use futures_util::TryStreamExt as _;
use layer2_core::agent_ownership::ScopedCandidate;
use layer2_core::sandbox::{Agent, AgentStatus, Worktree, WorktreeStatus};
use mongodb::options::{ReadConcern, WriteConcern};
use std::collections::BTreeMap;

mod child_finality;
mod effect_target;
mod removal;
mod renewal;
pub(in crate::store) use effect_target::{effect_runtime_target, pin_effect_target};
pub(in crate::store) use removal::stage_workspace_removal;
pub(in crate::store) use renewal::{
    live_workspace_operation_claim, operation_binding_matches, renew_workspace_claim,
};

pub(in crate::store) struct RemovalChildren {
    pub agents: Vec<Agent>,
    pub worktrees: BTreeMap<layer2_core::WorktreeId, Worktree>,
}

impl RemovalChildren {
    pub(in crate::store) fn identities(&self) -> mongodb::bson::Document {
        let mut agents: Vec<_> = self.agents.iter().map(|agent| agent.id.as_str()).collect();
        agents.sort_unstable();
        let worktrees: Vec<_> = self
            .worktrees
            .keys()
            .map(|worktree| worktree.as_str())
            .collect();
        doc! {"agents": agents, "worktrees": worktrees}
    }

    pub(in crate::store) fn is_terminal(&self) -> bool {
        self.agents
            .iter()
            .all(|agent| agent.status == AgentStatus::Deleted)
            && self
                .worktrees
                .values()
                .all(|worktree| worktree.status == WorktreeStatus::Removed)
    }

    pub(in crate::store) fn can_settle_offline(&self) -> bool {
        self.worktrees.values().all(|worktree| {
            worktree.status == WorktreeStatus::Removed
                || self.agents.iter().any(|agent| {
                    agent.status != AgentStatus::Deleted
                        && agent.worktree_id == worktree.id
                        && worktree.agent_id.as_ref() == Some(&agent.id)
                })
        })
    }

    pub(in crate::store) async fn lock(
        &self,
        store: &MongoSandboxStore,
        workspace: &Workspace,
        session: &mut mongodb::ClientSession,
    ) -> Result<(), ApplyError> {
        let agents = self.agents.iter().map(|agent| {
            (
                &store.agents,
                agent.id.as_str(),
                agent.revision,
                agent.status.name(),
            )
        });
        let worktrees = self.worktrees.values().map(|tree| {
            (
                &store.worktrees,
                tree.id.as_str(),
                tree.revision,
                tree.status.name(),
            )
        });
        for (collection, id, revision, status) in agents.chain(worktrees) {
            let filter = doc! {
                "_id": id,
                "owner": workspace.owner.as_str(),
                "sandbox_id": workspace.sandbox_id.as_str(),
                "workspace_id": workspace.id.as_str(),
                "status": status,
                "revision": signed(revision, "Workspace removal child revision")
                    .map_err(|detail| ApplyError::Domain(SandboxStoreError::Corrupt(detail)))?,
            };
            let locked = collection
                .update_one(filter, doc! {"$inc": {"removal_lock_fence": 1_i64}})
                .session(&mut *session)
                .await
                .map_err(ApplyError::Driver)?;
            if locked.matched_count != 1 {
                return Err(ApplyError::Domain(SandboxStoreError::Conflict));
            }
        }
        Ok(())
    }
}

pub(in crate::store) async fn read_removal_children(
    store: &MongoSandboxStore,
    workspace: &Workspace,
    tx: &mut mongodb::ClientSession,
) -> Result<RemovalChildren, ApplyError> {
    let filter = doc! {"workspace_id": workspace.id.as_str()};
    let mut tree_cursor = store
        .worktrees
        .find(filter.clone())
        .session(&mut *tx)
        .await
        .map_err(ApplyError::Driver)?;
    let trees: Vec<_> = tree_cursor
        .stream(&mut *tx)
        .try_collect()
        .await
        .map_err(ApplyError::Driver)?;
    let mut agent_cursor = store
        .agents
        .find(filter)
        .session(&mut *tx)
        .await
        .map_err(ApplyError::Driver)?;
    let agents: Vec<_> = agent_cursor
        .stream(tx)
        .try_collect()
        .await
        .map_err(ApplyError::Driver)?;
    parse_removal_children(workspace, trees, agents)
}

pub(in crate::store) fn parse_removal_children(
    workspace: &Workspace,
    trees: Vec<mongodb::bson::Document>,
    agents: Vec<mongodb::bson::Document>,
) -> Result<RemovalChildren, ApplyError> {
    let mut children = RemovalChildren {
        worktrees: BTreeMap::new(),
        agents: Vec::with_capacity(agents.len()),
    };
    for row in trees {
        let child = crate::store::worktrees::read_worktree(&row).map_err(ApplyError::Domain)?;
        if child.owner != workspace.owner
            || child.sandbox_id != workspace.sandbox_id
            || child.workspace_id != workspace.id
        {
            return Err(ApplyError::Domain(SandboxStoreError::Corrupt(
                "Workspace child Worktree lineage is inconsistent".into(),
            )));
        }
        children.worktrees.insert(child.id.clone(), child);
    }
    for row in agents {
        let child = crate::store::agents::read_agent(&row).map_err(ApplyError::Domain)?;
        let linked = children
            .worktrees
            .get(&child.worktree_id)
            .is_some_and(|worktree| worktree.agent_id.as_ref() == Some(&child.id));
        if child.owner != workspace.owner
            || child.sandbox_id != workspace.sandbox_id
            || child.workspace_id != workspace.id
            || (!linked && child.status != AgentStatus::Deleted)
        {
            return Err(ApplyError::Domain(SandboxStoreError::Corrupt(
                "Workspace child Agent lineage is inconsistent".into(),
            )));
        }
        if child.status == AgentStatus::Deleted
            && !child_finality::qualified_child_delete(
                &row,
                &child,
                children.worktrees.get(&child.worktree_id),
            )
        {
            return Err(ApplyError::Domain(SandboxStoreError::Conflict));
        }
        children.agents.push(child);
    }
    if children.worktrees.values().any(|tree| {
        tree.agent_id.as_ref().is_some_and(|id| {
            !children
                .agents
                .iter()
                .any(|agent| &agent.id == id && agent.worktree_id == tree.id)
        })
    }) {
        return Err(ApplyError::Domain(SandboxStoreError::Conflict));
    }
    Ok(children)
}

pub(in crate::store) async fn admitted_candidate(
    store: &MongoSandboxStore,
    id: &WorkspaceId,
) -> Result<Option<ScopedCandidate<Workspace>>, SandboxStoreError> {
    let row = store
        .workspaces
        .find_one(doc! {"_id": id.as_str()})
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
    Ok(row
        .as_ref()
        .map(|row| read_workspace(row).map(|workspace| (row, workspace)))
        .transpose()?
        .filter(|(row, workspace)| {
            row.get_document("op_lease").is_ok()
                || (legacy_initialize_candidate(workspace) && workspace.work.next_fence == 1)
        })
        .map(|(_, workspace)| ScopedCandidate {
            shard_id: layer2_core::sandbox_shard_id(workspace.sandbox_id.as_str()),
            sandbox_id: workspace.sandbox_id.clone(),
            id: workspace,
            placement_revision: 0,
        }))
}

pub(in crate::store) fn legacy_initialize_candidate(workspace: &Workspace) -> bool {
    workspace.is_initial_preparation() && workspace.work.attempts == 0
}

pub(in crate::store) async fn operation(
    store: &MongoSandboxStore,
    workspace: &Workspace,
) -> Result<(ActiveOpLease, u64), SandboxStoreError> {
    let work = crate::store::work_claim_authority::workspace_claim(workspace)?;
    let row = store.workspaces.find_one(doc! {"$and": [
        work,
        {
            "revision": signed(workspace.revision, "Workspace claim revision").map_err(SandboxStoreError::Corrupt)?,
            "$expr": live_workspace_operation_claim(),
        },
    ]})
        .projection(doc! {"op_lease": 1})
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
        .ok_or(SandboxStoreError::Conflict)?;
    let lease = row
        .get_document("op_lease")
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    let active: ActiveOpLease = mongodb::bson::deserialize_from_document(lease.clone())
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    let originating_fence = active.originating_fence();
    Ok((active, originating_fence))
}

pub(in crate::store) async fn start_paused_settlement(
    session: &mut mongodb::ClientSession,
) -> Result<(), mongodb::error::Error> {
    // The worker's prior parent binding is the live runtime that just stopped.
    // apply_removal guards the original child custody and the freshly read
    // Paused parent in this snapshot.
    session
        .start_transaction()
        .read_concern(ReadConcern::snapshot())
        .write_concern(WriteConcern::majority())
        .await?;
    crate::store::transaction_barrier::open(session).await
}

pub(in crate::store) async fn settle_paused_workspace_removal(
    store: &MongoSandboxStore,
    tx: &mut mongodb::ClientSession,
    workspace: Workspace,
    lease: &ActiveOpLease,
    parent: &TombstoneParent<'_>,
    children: &RemovalChildren,
    at: &str,
) -> Result<Workspace, ApplyError> {
    if parent.sandbox.status != layer2_core::sandbox::SandboxStatus::Paused
        || parent.sandbox.runtime.is_some()
        || workspace.sandbox_id != parent.sandbox.id
        || workspace.owner != parent.sandbox.owner
        || workspace.status != WorkspaceStatus::Removing
        || lease.op_kind != MajorOpKind::RemoveWorkspace
    {
        return Err(ApplyError::Domain(SandboxStoreError::Conflict));
    }
    if layer2_core::profiles::validate_workspace_name(&workspace.name).is_err()
        || workspace.path != format!("/home/cma/{}", workspace.name)
    {
        return Err(ApplyError::Domain(SandboxStoreError::Corrupt(
            "Workspace directory does not match its admitted name".into(),
        )));
    }
    let paths = crate::store::workspace_removal::removal_tombstones(&workspace, children)?;
    store.append_dir_tombstones(tx, parent, &paths).await?;
    settle_workspace_removal(store, tx, workspace, lease, at).await
}

pub(in crate::store) async fn settle_workspace_removal(
    store: &MongoSandboxStore,
    tx: &mut mongodb::ClientSession,
    mut workspace: Workspace,
    lease: &ActiveOpLease,
    at: &str,
) -> Result<Workspace, ApplyError> {
    if workspace.status != WorkspaceStatus::Removing
        || lease.op_kind != MajorOpKind::RemoveWorkspace
    {
        return Err(ApplyError::Domain(SandboxStoreError::Conflict));
    }
    workspace.work.reset_schedule(at.to_owned());
    workspace
        .transition(WorkspaceStatus::Removed, at.to_owned(), None)
        .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string())))?;
    let fields = workspace_replacement_fields(&workspace).map_err(ApplyError::Domain)?;
    let outcome = transition_with_fence(
        &store.workspaces,
        tx,
        workspace.id.as_str(),
        lease.op_fence,
        "removing",
        doc! {"$set": fields},
    )
    .await
    .map_err(|error| match error {
        GuardedWriteError::Mongo(error) => ApplyError::Driver(error),
        GuardedWriteError::Invalid(detail) => {
            ApplyError::Domain(SandboxStoreError::Corrupt(detail))
        }
    })?;
    if outcome != TransitionOutcome::Applied {
        return Err(ApplyError::Domain(SandboxStoreError::Conflict));
    }
    append_in_transaction(
        store,
        tx,
        &workspace.sandbox_id,
        at.to_owned(),
        SandboxEventKind::WorkspaceRemoved {
            workspace_id: workspace.id.clone(),
        },
    )
    .await?;
    Ok(workspace)
}

pub(super) fn initial_workspace_lease(
    workspace: &Workspace,
    at: &str,
) -> Result<ActiveOpLease, ApplyError> {
    let admitted_at = mongodb::bson::DateTime::parse_rfc3339_str(at)
        .map_err(|_| {
            ApplyError::Domain(SandboxStoreError::InvalidTransaction(
                "invalid Workspace operation admission time",
            ))
        })?
        .timestamp_millis();
    // A public request can arrive outside the Workspace's assigned shard.
    // Publish the operation and its deadline with immediately claimable custody.
    let mut lease = ActiveOpLease::successor(
        None,
        format!("workspace:{}:create", workspace.id),
        MajorOpKind::CreateWorkspace,
        "workspace-admission".into(),
        admitted_at,
    )
    .ok_or(ApplyError::Domain(SandboxStoreError::Conflict))?;
    lease.lease_until_ms = admitted_at;
    Ok(lease)
}

pub(super) fn lease_bson(lease: &ActiveOpLease) -> Result<Bson, SandboxStoreError> {
    mongodb::bson::serialize_to_bson(lease)
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
}

pub(super) async fn reconcile_workspace_admission(
    store: &MongoSandboxStore,
    expected: &Workspace,
    lease: &ActiveOpLease,
) -> Result<bool, SandboxStoreError> {
    let row = store
        .workspaces
        .find_one(doc! {
            "_id": expected.id.as_str(),
            "op_lease": lease_bson(lease)?,
        })
        .read_concern(mongodb::options::ReadConcern::majority())
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
    let actual = row.as_ref().map(read_workspace).transpose()?;
    Ok(actual.as_ref() == Some(expected))
}

impl MongoSandboxStore {
    pub(super) async fn commit_workspace_admission(
        &self,
        admission: WorkspaceAdmission,
        catalogue: bool,
    ) -> Result<WorkspaceAdmissionResult, SandboxStoreError> {
        validate_fresh(&admission.workspace, admission.kind)?;
        let mut last_transient = None;
        for attempt in 0..TRANSACTION_ATTEMPTS {
            retry_delay(attempt).await;
            let mut session = self
                .client
                .start_session()
                .await
                .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
            if let Err(error) = start_transaction(&mut session).await {
                if is_transient(&error) {
                    last_transient = Some(error.to_string());
                    continue;
                }
                return Err(SandboxStoreError::Unavailable(error.to_string()));
            }
            let receipt = match apply_admission(self, &admission, catalogue, &mut session).await {
                Ok(receipt) => receipt,
                Err(ApplyError::Domain(error)) => {
                    let _ = session.abort_guarded().await;
                    return Err(error);
                }
                Err(ApplyError::Retry(error)) | Err(ApplyError::Driver(error))
                    if is_transient(&error) =>
                {
                    let _ = session.abort_guarded().await;
                    last_transient = Some(error.to_string());
                    continue;
                }
                Err(ApplyError::Retry(error)) => {
                    let _ = session.abort_guarded().await;
                    last_transient = Some(error.to_string());
                    continue;
                }
                Err(ApplyError::Driver(error)) => {
                    let _ = session.abort_guarded().await;
                    return Err(SandboxStoreError::Unavailable(error.to_string()));
                }
            };
            match commit_transaction(&mut session).await {
                CommitOutcome::Committed => return Ok(receipt.committed_result(self)),
                CommitOutcome::Retry(error) => last_transient = Some(error.to_string()),
                CommitOutcome::Unknown(error) => {
                    return if reconcile_admission(self, &receipt).await? {
                        Ok(receipt.committed_result(self))
                    } else {
                        Err(SandboxStoreError::Unavailable(format!(
                            "workspace admission commit remained unknown: {error}"
                        )))
                    };
                }
                CommitOutcome::Failed(error) => {
                    return Err(SandboxStoreError::Unavailable(error.to_string()));
                }
            }
        }
        Err(exhausted("workspace admission", last_transient))
    }
    pub(in crate::store) async fn commit_workspace_removal(
        &self,
        id: &WorkspaceId,
        owner: &SubjectId,
        now: String,
        claimed: Option<&Workspace>,
    ) -> Result<Workspace, SandboxStoreError> {
        let mut last_transient = None;
        for attempt in 0..TRANSACTION_ATTEMPTS {
            retry_delay(attempt).await;
            let mut session = self
                .client
                .start_session()
                .await
                .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
            let opened = if claimed.is_some() {
                TransactionScope::start_workspace_offline_removal(&mut session).await
            } else {
                TransactionScope::start(&mut session).await
            };
            let scope = match opened {
                Ok(scope) => scope,
                Err(error) if is_transient(&error) => {
                    last_transient = Some(error.to_string());
                    continue;
                }
                Err(error) => return Err(SandboxStoreError::Unavailable(error.to_string())),
            };
            let workspace = match apply_removal(self, id, owner, &now, claimed, scope).await {
                Ok(workspace) => workspace,
                Err(ApplyError::Domain(error)) => {
                    let _ = session.abort_guarded().await;
                    return Err(error);
                }
                Err(ApplyError::Retry(error)) | Err(ApplyError::Driver(error))
                    if is_transient(&error) =>
                {
                    let _ = session.abort_guarded().await;
                    last_transient = Some(error.to_string());
                    continue;
                }
                Err(ApplyError::Retry(error)) => {
                    let _ = session.abort_guarded().await;
                    last_transient = Some(error.to_string());
                    continue;
                }
                Err(ApplyError::Driver(error)) => {
                    let _ = session.abort_guarded().await;
                    return Err(SandboxStoreError::Unavailable(error.to_string()));
                }
            };
            match commit_transaction(&mut session).await {
                CommitOutcome::Committed => return Ok(workspace),
                CommitOutcome::Retry(error) => last_transient = Some(error.to_string()),
                CommitOutcome::Unknown(error) => {
                    return if reconcile_workspace(self, &workspace).await? {
                        Ok(workspace)
                    } else {
                        Err(SandboxStoreError::Unavailable(format!(
                            "workspace removal admission commit remained unknown: {error}"
                        )))
                    };
                }
                CommitOutcome::Failed(error) => {
                    return Err(SandboxStoreError::Unavailable(error.to_string()));
                }
            }
        }
        Err(exhausted("workspace removal admission", last_transient))
    }
}

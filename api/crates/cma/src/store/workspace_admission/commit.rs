//! Retry catalogue and snapshot workspace admissions with the same transaction.
use super::*;
use crate::store::workspace_removal::TombstoneParent;
use crate::store::workspaces::workspace_replacement_fields;
use cma_am_mongo_primitives::guarded::{
    transition_with_fence, GuardedWriteError, TransitionOutcome,
};
use futures_util::TryStreamExt as _;
use layer2_core::agent_ownership::ScopedCandidate;
use layer2_core::sandbox::{Agent, AgentStatus, Worktree, WorktreeStatus};
use mongodb::options::{ReadConcern, WriteConcern};
use std::collections::BTreeMap;

pub(in crate::store) struct RemovalChildren {
    pub agents: Vec<Agent>,
    pub worktrees: BTreeMap<layer2_core::WorktreeId, Worktree>,
}

impl RemovalChildren {
    pub(in crate::store) fn is_terminal(&self) -> bool {
        self.agents
            .iter()
            .all(|agent| agent.status == AgentStatus::Deleted)
            && self
                .worktrees
                .values()
                .all(|worktree| worktree.status == WorktreeStatus::Removed)
    }
}

pub(in crate::store) async fn read_removal_children(
    store: &MongoSandboxStore,
    workspace: &Workspace,
    tx: &mut mongodb::ClientSession,
) -> Result<RemovalChildren, ApplyError> {
    let filter = doc! {"workspace_id": workspace.id.as_str()};
    let worktrees = {
        let mut cursor = store
            .worktrees
            .find(filter.clone())
            .session(&mut *tx)
            .await
            .map_err(ApplyError::Driver)?;
        let mut items = BTreeMap::new();
        let mut rows = cursor.stream(&mut *tx);
        while let Some(row) = rows.try_next().await.map_err(ApplyError::Driver)? {
            let child = crate::store::worktrees::read_worktree(&row).map_err(ApplyError::Domain)?;
            if child.owner != workspace.owner
                || child.sandbox_id != workspace.sandbox_id
                || child.workspace_id != workspace.id
            {
                return Err(ApplyError::Domain(SandboxStoreError::Corrupt(
                    "Workspace child Worktree lineage is inconsistent".into(),
                )));
            }
            items.insert(child.id.clone(), child);
        }
        items
    };
    let agents = {
        let mut cursor = store
            .agents
            .find(filter)
            .session(&mut *tx)
            .await
            .map_err(ApplyError::Driver)?;
        let mut rows = cursor.stream(tx);
        let mut items = Vec::new();
        while let Some(row) = rows.try_next().await.map_err(ApplyError::Driver)? {
            let child = crate::store::agents::read_agent(&row).map_err(ApplyError::Domain)?;
            let linked = worktrees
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
            items.push(child);
        }
        items
    };
    Ok(RemovalChildren { agents, worktrees })
}

pub(in crate::store) async fn admitted_candidate(
    store: &MongoSandboxStore,
    id: &WorkspaceId,
) -> Result<Option<ScopedCandidate<Workspace>>, SandboxStoreError> {
    let row = store
        .workspaces
        .find_one(doc! {
            "_id": id.as_str(),
            "op_lease": {"$type": "object"},
        })
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
    Ok(row
        .as_ref()
        .map(read_workspace)
        .transpose()?
        .map(|workspace| ScopedCandidate {
            shard_id: layer2_core::sandbox_shard_id(workspace.sandbox_id.as_str()),
            sandbox_id: workspace.sandbox_id.clone(),
            id: workspace,
            placement_revision: 0,
        }))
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
            "$expr": { "$and": [
                {"$gt": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]},
                {"$eq": ["$op_lease.owner_member", "$record.work.lease.holder"]},
            ]},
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
    let originating_fence = match lease.get("admitted_fence") {
        None => active.op_fence,
        Some(Bson::Int64(value)) => {
            u64::try_from(*value).map_err(|_| SandboxStoreError::Conflict)?
        }
        _ => return Err(SandboxStoreError::Conflict),
    };
    if originating_fence == 0 || originating_fence > active.op_fence {
        return Err(SandboxStoreError::Conflict);
    }
    Ok((active, originating_fence))
}

pub(in crate::store) async fn renew_workspace_operation(
    store: &MongoSandboxStore,
    claimed: &Workspace,
) -> Result<bool, SandboxStoreError> {
    let claim = crate::store::work_claim_authority::workspace_claim(claimed)?;
    let duration_ms = i64::try_from(ActiveOpLease::LEASE_DURATION.as_millis())
        .map_err(|_| SandboxStoreError::Conflict)?;
    let result = store
        .workspaces
        .update_one(
            doc! {"$and": [
                claim,
                {"$or": [
                    {"op_lease": {"$exists": false}},
                    {"$expr": {"$and": [
                        {"$eq": ["$op_lease.owner_member", "$record.work.lease.holder"]},
                        {"$gt": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]},
                    ]}},
                ]},
            ]},
            vec![doc! {"$set": {"op_lease": {"$cond": [
                {"$eq": [{"$type": "$op_lease"}, "missing"]},
                "$$REMOVE",
                {"$mergeObjects": ["$op_lease", {"lease_until_ms": {"$max": [
                    "$op_lease.lease_until_ms",
                    {"$add": [{"$toLong": "$$NOW"}, duration_ms]},
                ]}}]},
            ]}}}],
        )
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
    Ok(result.matched_count == 1)
}

async fn start_paused_settlement(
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
    mut workspace: Workspace,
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
    workspace
        .work
        .schedule(WorkspaceWorkStep::None, at.to_owned());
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
                CommitOutcome::Committed => return Ok(receipt.result()),
                CommitOutcome::Retry(error) => last_transient = Some(error.to_string()),
                CommitOutcome::Unknown(error) => {
                    return if reconcile_admission(self, &receipt).await? {
                        Ok(receipt.result())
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
                start_paused_settlement(&mut session).await
            } else {
                start_transaction(&mut session).await
            };
            if let Err(error) = opened {
                if is_transient(&error) {
                    last_transient = Some(error.to_string());
                    continue;
                }
                return Err(SandboxStoreError::Unavailable(error.to_string()));
            }
            let workspace = match apply_removal(self, id, owner, &now, claimed, &mut session).await
            {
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

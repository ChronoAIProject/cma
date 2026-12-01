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
    workspace.status == WorkspaceStatus::Preparing
        && workspace.work.step == WorkspaceWorkStep::Prepare
        && workspace.work.attempts == 0
        && workspace.work.prepare_recovery.is_none()
        && workspace.resolved_commit.is_none()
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

pub(in crate::store) async fn renew_workspace_claim(
    store: &MongoSandboxStore,
    claimed: &Workspace,
    requested_until: &str,
    short: bool,
) -> Result<Option<layer2_core::sandbox::store::WorkLeaseGrant>, SandboxStoreError> {
    use super::super::work_publication::{
        renewal_parent_is_covered, retry_workspace_write, workspace_deadline, FenceError,
    };
    use layer2_core::sandbox::store::{WorkAuthority, WorkLeaseGrant, WORK_RENEW_SECONDS};
    use std::time::Duration;
    use tokio::time::Instant;

    let deadline = if short
        && store.workspace_authority_retry
        && matches!(
            claimed.work.step,
            WorkspaceWorkStep::Prepare | WorkspaceWorkStep::Setup
        ) {
        workspace_deadline(claimed)?
            .map(|until| until.min(Instant::now() + Duration::from_secs(WORK_RENEW_SECONDS)))
    } else {
        None
    };
    retry_workspace_write(deadline, "renewal", || async {
        let reuse_parent_fence = short && renewal_parent_is_covered(store, claimed)?;
        let mut session = store.client.start_session().await?;
        start_transaction(&mut session).await.map_err(|error| {
            match error.get_custom::<SandboxStoreError>().cloned() {
                Some(refusal) => FenceError::Domain(refusal),
                None => FenceError::Driver(error),
            }
        })?;
        let outcome = async {
            if reuse_parent_fence {
                WorkAuthority::current()?;
            } else if !super::super::work_lease_parent::fence_parent_transaction(
                store,
                claimed,
                &mut session,
            )
            .await?
            {
                return Ok(None);
            }

            let identity = crate::store::work_claim_authority::workspace_claim(claimed)?;
            let row = store
                .workspaces
                .find_one(identity.clone())
                .projection(doc! {"op_lease": 1, "workspace_operation_claim": 1})
                .session(&mut session)
                .await?;
            let Some(row) = row else {
                return Ok(None);
            };
            if row.contains_key("op_lease") || row.contains_key("workspace_operation_claim") {
                return renew_workspace_operation(store, identity, requested_until, &mut session)
                    .await;
            }

            let legacy = doc! {"$and": [identity, {
                "op_lease": {"$exists": false},
                "workspace_operation_claim": {"$exists": false},
            }]};
            if short {
                super::super::work_lease_renewal::grant_in_transaction(
                    &store.workspaces,
                    legacy,
                    requested_until,
                    &mut session,
                )
                .await
            } else {
                super::super::work_lease_renewal::renew(
                    &store.workspaces,
                    legacy,
                    requested_until,
                    Some(&mut session),
                )
                .await
                .map(|grant| {
                    grant.map(|expires_at| WorkLeaseGrant {
                        expires_at,
                        valid_for: Duration::ZERO,
                    })
                })
                .map_err(FenceError::Domain)
            }
        }
        .await;
        match outcome {
            Ok(Some(grant)) => match commit_transaction(&mut session).await {
                CommitOutcome::Committed => Ok(Some(grant)),
                CommitOutcome::Retry(error) => Err(FenceError::Driver(error)),
                CommitOutcome::Unknown(error) | CommitOutcome::Failed(error) => {
                    Err(SandboxStoreError::Unavailable(error.to_string()).into())
                }
            },
            other => {
                if let Err(error) = session.abort_guarded().await {
                    tracing::warn!(%error, "Workspace renewal abort was not acknowledged");
                }
                other
            }
        }
    })
    .await
}

async fn renew_workspace_operation(
    store: &MongoSandboxStore,
    identity: mongodb::bson::Document,
    requested_until: &str,
    session: &mut mongodb::ClientSession,
) -> Result<
    Option<layer2_core::sandbox::store::WorkLeaseGrant>,
    super::super::work_publication::FenceError,
> {
    use layer2_core::sandbox::store::WorkLeaseGrant;
    use mongodb::{bson::DateTime, options::ReturnDocument};

    let requested = layer2_core::seconds_from_rfc3339(requested_until)
        .and_then(|seconds| seconds.checked_mul(1_000))
        .and_then(|millis| i64::try_from(millis).ok())
        .map(DateTime::from_millis)
        .ok_or(SandboxStoreError::Conflict)?;
    let lease_ms = i64::try_from(ActiveOpLease::LEASE_DURATION.as_millis())
        .map_err(|_| SandboxStoreError::Conflict)?;
    let next = doc! {"$add": [{"$toLong": "$$NOW"}, lease_ms]};
    let until = doc! {"$dateToString": {
        "format": "%Y-%m-%dT%H:%M:%SZ",
        "date": {"$min": [
            {"$max": [{"$convert": {"input": "$work_lease_expires_at", "to": "date", "onError": Bson::Null, "onNull": Bson::Null}}, requested]},
            {"$toDate": next.clone()},
        ]},
        "timezone": "UTC",
    }};
    let row = store.workspaces.find_one_and_update(doc! {"$and": [identity, {
        "document_schema_version": super::super::work_schema::versions(),
        "$expr": {"$and": [
            {"$eq": [{"$type": "$op_lease"}, "object"]},
            {"$eq": [{"$type": "$workspace_operation_claim"}, "object"]},
            {"$in": [{"$type": "$op_lease.lease_until_ms"}, ["int", "long"]]},
            {"$in": [{"$type": "$op_lease.deadline_at_ms"}, ["int", "long"]]},
            {"$in": [{"$type": "$op_lease.op_fence"}, ["int", "long"]]},
            {"$in": [{"$type": "$workspace_operation_claim.work_fence"}, ["int", "long"]]},
            {"$eq": ["$workspace_operation_claim.work_fence", "$record.work.lease.fence"]},
            {"$eq": [{"$type": "$op_lease.op_id"}, "string"]},
            {"$ne": ["$op_lease.op_id", ""]},
            {"$eq": ["$op_lease.op_id", "$workspace_operation_claim.op_id"]},
            {"$eq": ["$op_lease.op_kind", "$workspace_operation_claim.op_kind"]},
            {"$or": [
                {"$and": [{"$eq": ["$status", "preparing"]}, {"$eq": ["$op_lease.op_kind", "create_workspace"]}]},
                {"$and": [{"$eq": ["$status", "removing"]}, {"$eq": ["$op_lease.op_kind", "remove_workspace"]}]},
            ]},
            {"$eq": ["$op_lease.op_fence", "$workspace_operation_claim.op_fence"]},
            {"$gt": ["$op_lease.op_fence", 0_i64]},
            {"$eq": ["$op_lease.owner_member", "$record.work.lease.holder"]},
            {"$eq": ["$op_lease.owner_member", "$workspace_operation_claim.owner_member"]},
            {"$eq": ["$op_lease.phase", "$workspace_operation_claim.phase"]},
            {"$in": ["$op_lease.phase", ["executing", "fencing_rollback"]]},
            {"$eq": ["$op_lease.deadline_at_ms", "$workspace_operation_claim.deadline_at_ms"]},
            {"$gt": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]},
            {"$lte": ["$op_lease.lease_until_ms", next.clone()]},
            {"$gt": [requested, "$$NOW"]},
            {"$gt": [until.clone(), {"$dateToString": {
                "date": "$$NOW", "format": "%Y-%m-%dT%H:%M:%SZ", "timezone": "UTC",
            }}]},
        ]},
    }]}, vec![doc! {"$set": {
        "op_lease.lease_until_ms": next,
        "work_lease_expires_at": until.clone(),
        "record.work.lease.expires_at": until,
    }}])
        .return_document(ReturnDocument::After)
        .projection(doc! {
            "work_lease_expires_at": 1,
            "remaining_millis": {"$subtract": [{"$toDate": "$work_lease_expires_at"}, "$$NOW"]},
        })
        .session(session)
        .await?;
    row.map(|row| {
        let until = row
            .get_str("work_lease_expires_at")
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        let remaining = row
            .get_i64("remaining_millis")
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        WorkLeaseGrant::new(until.to_owned(), remaining)
    })
    .transpose()
    .map_err(Into::into)
}

pub(in crate::store) fn effect_runtime_target(
    lease: &ActiveOpLease,
    parent: &layer2_core::sandbox::Sandbox,
) -> Result<mongodb::bson::Document, SandboxStoreError> {
    let runtime = parent
        .runtime
        .as_ref()
        .ok_or(SandboxStoreError::SandboxNotReady)?;
    let generation = runtime
        .provision_generation
        .filter(|value| *value != 0 && *value == parent.lifecycle.runtime_generation_high_water)
        .ok_or(SandboxStoreError::SandboxNotReady)?;
    let boot = runtime
        .boot_id
        .as_deref()
        .filter(|id| !id.is_empty())
        .ok_or(SandboxStoreError::SandboxNotReady)?;
    let retained_home = parent
        .lifecycle
        .home
        .as_ref()
        .and_then(|home| home.attachment())
        .ok_or(SandboxStoreError::SandboxNotReady)?
        .identity()
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    Ok(doc! {
        "operation": &lease.op_id,
        "runtime": &runtime.runtime_id,
        "generation": signed(generation, "Workspace effect generation").map_err(SandboxStoreError::Corrupt)?,
        "boot": boot,
        "home": retained_home,
    })
}

pub(in crate::store) async fn pin_effect_target(
    store: &MongoSandboxStore,
    claimed: &Workspace,
    lease: &ActiveOpLease,
    parent: &layer2_core::sandbox::Sandbox,
    removal_agents: &[Agent],
) -> Result<(), SandboxStoreError> {
    use crate::store::transaction_terminal::GuardedTerminal as _;
    use layer2_core::sandbox::store::WorkAuthority;

    WorkAuthority::current()?;
    if claimed.sandbox_id != parent.id || claimed.owner != parent.owner {
        return Err(SandboxStoreError::Conflict);
    }
    let (status, kind) = match (claimed.status, lease.op_kind) {
        (WorkspaceStatus::Preparing, MajorOpKind::CreateWorkspace) => {
            ("preparing", "create_workspace")
        }
        (WorkspaceStatus::Removing, MajorOpKind::RemoveWorkspace) => {
            ("removing", "remove_workspace")
        }
        _ => return Err(SandboxStoreError::Conflict),
    };
    let target = effect_runtime_target(lease, parent)?;
    let custody = crate::store::work_claim_authority::workspace_claim(claimed)?;
    let phase = mongodb::bson::serialize_to_bson(&lease.phase)
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    let parent_status =
        super::super::work_publication::workspace::effect_parent_status(claimed, parent)?;
    let parent_filter = crate::store::work_publication::parent(
        doc! {
            "_id": parent.id.as_str(),
            "owner": parent.owner.as_str(),
            "status": parent_status,
            "revision": signed(parent.revision, "Workspace effect parent revision").map_err(SandboxStoreError::Corrupt)?,
        },
        parent.id.as_str(),
    )?;
    let target_condition = if lease.phase == layer2_core::sandbox::lifecycle::OpExecPhase::Executing
    {
        doc! {"$or": [
            {
                "workspace_effect_target": {"$exists": false},
                "$expr": {"$lt": [{"$toLong": "$$NOW"}, "$op_lease.deadline_at_ms"]},
            },
            {"workspace_effect_target": &target},
        ]}
    } else {
        doc! {"workspace_effect_target": &target}
    };
    let claim_filter = doc! {
        "_id": claimed.id.as_str(),
        "revision": signed(claimed.revision, "Workspace claim revision").map_err(SandboxStoreError::Corrupt)?,
        "status": status,
        "op_lease.op_id": &lease.op_id,
        "op_lease.op_kind": kind,
        "op_lease.op_fence": signed(lease.op_fence, "Workspace operation fence").map_err(SandboxStoreError::Corrupt)?,
        "op_lease.phase": phase,
        "op_lease.owner_member": &lease.owner_member,
        "op_lease.deadline_at_ms": lease.deadline_at_ms,
        "$expr": {"$gt": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]},
    };
    let unavailable =
        |error: mongodb::error::Error| SandboxStoreError::Unavailable(error.to_string());
    let mut tx = store.client.start_session().await.map_err(unavailable)?;
    start_transaction(&mut tx).await.map_err(unavailable)?;
    let locked = store
        .sandboxes
        .update_one(
            parent_filter,
            doc! {"$inc": {"runtime_writer_claim_fence": 1_i64}},
        )
        .session(&mut tx)
        .await
        .map_err(unavailable)?;
    if locked.matched_count != 1 {
        let _ = tx.abort_guarded().await;
        return Err(SandboxStoreError::Conflict);
    }
    let mut filters = vec![custody, target_condition, claim_filter];
    if lease.op_kind == MajorOpKind::RemoveWorkspace {
        let children = read_removal_children(store, claimed, &mut tx)
            .await
            .map_err(|error| match error {
                ApplyError::Domain(error) => error,
                ApplyError::Driver(error) | ApplyError::Retry(error) => unavailable(error),
            })?;
        let mut observed: Vec<_> = removal_agents
            .iter()
            .map(|agent| agent.id.as_str())
            .collect();
        observed.sort_unstable();
        let mut current: Vec<_> = children
            .agents
            .iter()
            .map(|agent| agent.id.as_str())
            .collect();
        current.sort_unstable();
        if observed != current {
            let _ = tx.abort_guarded().await;
            return Err(SandboxStoreError::Conflict);
        }
        filters.push(doc! {"workspace_removal_victims": children.identities()});
    }
    let changed = store
        .workspaces
        .update_one(
            doc! {"$and": filters},
            doc! {"$set": {"workspace_effect_target": target}},
        )
        .session(&mut tx)
        .await
        .map_err(unavailable)?;
    if changed.matched_count != 1 {
        let _ = tx.abort_guarded().await;
        return Err(SandboxStoreError::Conflict);
    }
    match commit_transaction(&mut tx).await {
        CommitOutcome::Committed => Ok(()),
        CommitOutcome::Retry(error)
        | CommitOutcome::Unknown(error)
        | CommitOutcome::Failed(error) => Err(unavailable(error)),
    }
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

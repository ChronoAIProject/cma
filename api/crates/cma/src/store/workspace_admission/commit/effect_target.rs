//! Pin the runtime and removal victims for Workspace effects.

use super::*;
use cma_am_mongo_primitives::guarded::transition_with_fence_where;
pub(in crate::store) use cma_core_store::workspace_effect_target::effect_runtime_target;
use cma_core_store::workspace_effect_target::prepare_workspace_effect;
use layer2_core::sandbox::{lifecycle::MajorOpKind, Agent};
use mongodb::bson;

pub(in crate::store) async fn pin_effect_target(
    store: &MongoSandboxStore,
    claimed: &Workspace,
    lease: &ActiveOpLease,
    parent: &layer2_core::sandbox::Sandbox,
    removal_agents: &[Agent],
) -> Result<(), SandboxStoreError> {
    match pin_effect_target_outcome(store, claimed, lease, parent, removal_agents).await? {
        TransitionOutcome::Applied => Ok(()),
        TransitionOutcome::Superseded | TransitionOutcome::StaleFence => {
            Err(SandboxStoreError::Conflict)
        }
    }
}

pub(in crate::store) async fn pin_effect_target_outcome(
    store: &MongoSandboxStore,
    claimed: &Workspace,
    lease: &ActiveOpLease,
    parent: &layer2_core::sandbox::Sandbox,
    removal_agents: &[Agent],
) -> Result<TransitionOutcome, SandboxStoreError> {
    pin_target(store, claimed, lease, parent, removal_agents, None).await
}

pub(in crate::store) async fn pin_initialization_target(
    store: &MongoSandboxStore,
    claimed: &Workspace,
    lease: &ActiveOpLease,
    parent: &layer2_core::sandbox::Sandbox,
    pod: Option<&layer3_adapter::RetainedRuntimePod>,
) -> Result<(), SandboxStoreError> {
    match pin_target(store, claimed, lease, parent, &[], pod).await? {
        TransitionOutcome::Applied => Ok(()),
        TransitionOutcome::Superseded | TransitionOutcome::StaleFence => {
            Err(SandboxStoreError::Conflict)
        }
    }
}

pub(in crate::store) const WORKSPACE_PREDECESSOR_POD: &str = "workspace_effect_predecessor_pod_v1";

async fn pin_target(
    store: &MongoSandboxStore,
    claimed: &Workspace,
    lease: &ActiveOpLease,
    parent: &layer2_core::sandbox::Sandbox,
    removal_agents: &[Agent],
    pod: Option<&layer3_adapter::RetainedRuntimePod>,
) -> Result<TransitionOutcome, SandboxStoreError> {
    use crate::store::transaction_terminal::GuardedTerminal as _;
    use layer2_core::sandbox::store::WorkAuthority;

    WorkAuthority::current()?;
    let effect = prepare_workspace_effect(
        claimed,
        lease,
        parent,
        crate::store::work_publication::workspace::effect_parent_status,
        crate::store::work_publication::parent,
    )?;
    let unavailable =
        |error: mongodb::error::Error| SandboxStoreError::Unavailable(error.to_string());
    let mut tx = store.client.start_session().await.map_err(unavailable)?;
    start_transaction(&mut tx).await.map_err(unavailable)?;
    let locked = store
        .sandboxes
        .find_one_and_update(
            effect.parent_filter,
            doc! {"$inc": {"runtime_writer_claim_fence": 1_i64}},
        )
        .session(&mut tx)
        .await
        .map_err(unavailable)?;
    let Some(locked) = locked else {
        let _ = tx.abort_guarded().await;
        return Err(SandboxStoreError::Conflict);
    };
    let current = crate::store::sandboxes::read_sandbox(&locked)?;
    if crate::store::work_publication::workspace::effect_parent_status(claimed, &current)?
        != effect.parent_status
        || current.credential.key_generation != parent.credential.key_generation
        || current.operation_lease() != parent.operation_lease()
        || effect_runtime_target(lease, &current)? != effect.target
    {
        let _ = tx.abort_guarded().await;
        return Err(SandboxStoreError::Conflict);
    }
    let mut filters = effect.filters;
    let mut fields = doc! {"workspace_effect_target": effect.target};
    if let Some(pod) = pod {
        let target = fields
            .get_document("workspace_effect_target")
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        let generation = i64::try_from(pod.generation).map_err(|_| SandboxStoreError::Conflict)?;
        let member = current
            .lifecycle
            .home
            .as_ref()
            .and_then(|home| home.receipt.as_ref())
            .and_then(|receipt| receipt.native_authority.as_ref());
        if lease.op_kind != MajorOpKind::CreateWorkspace
            || pod.sandbox_id != current.id.as_str()
            || target.get_str("runtime").ok() != Some(pod.runtime_id.as_str())
            || target.get_i64("generation").ok() != Some(generation)
            || target.get_str("boot").ok() != Some(pod.boot_id.as_str())
            || target.get_str("home").ok() != Some(pod.home_identity.as_str())
            || member.is_none_or(|native| native.sandbox_uid != pod.member_uid)
            || pod.pod_uid.is_empty()
            || pod.request_sha256.is_empty()
        {
            let _ = tx.abort_guarded().await;
            return Err(SandboxStoreError::Conflict);
        }
        let encoded = bson::serialize_to_document(pod)
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        let evidence = doc! {"operation": &lease.op_id, "pod": encoded};
        let prior = store
            .workspaces
            .find_one(doc! {"_id": claimed.id.as_str()})
            .projection(doc! {"workspace_effect_target": 1, (WORKSPACE_PREDECESSOR_POD): 1})
            .session(&mut tx)
            .await
            .map_err(unavailable)?
            .ok_or(SandboxStoreError::Conflict)?;
        if !prior.contains_key("workspace_effect_target") {
            filters.push(doc! {"workspace_effect_target": {"$exists": false}, (WORKSPACE_PREDECESSOR_POD): {"$exists": false}});
            fields.insert(WORKSPACE_PREDECESSOR_POD, evidence);
        } else if let Some(stored) = prior.get(WORKSPACE_PREDECESSOR_POD) {
            if stored.as_document() != Some(&evidence) {
                let _ = tx.abort_guarded().await;
                return Err(SandboxStoreError::Conflict);
            }
            filters.push(doc! {"$expr": {"$eq": [format!("${WORKSPACE_PREDECESSOR_POD}"), {"$literal": evidence}]}});
        }
    }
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
        if observed != current || !children.is_terminal() {
            let _ = tx.abort_guarded().await;
            return Err(SandboxStoreError::Conflict);
        }
        children
            .lock(&store.agents, &store.worktrees, claimed, &mut tx)
            .await
            .map_err(|error| match error {
                ApplyError::Domain(error) => error,
                ApplyError::Driver(error) | ApplyError::Retry(error) => unavailable(error),
            })?;
        filters.push(doc! {"workspace_removal_victims": children.identities()});
    }
    let outcome = transition_with_fence_where(
        &store.workspaces,
        &mut tx,
        claimed.id.as_str(),
        lease.op_fence,
        effect.status,
        doc! {"$and": filters},
        doc! {"$set": fields},
    )
    .await
    .map_err(|error| match error {
        GuardedWriteError::Invalid(detail) => SandboxStoreError::Corrupt(detail),
        GuardedWriteError::Mongo(error) => unavailable(error),
    })?;
    if outcome != TransitionOutcome::Applied {
        let _ = tx.abort_guarded().await;
        return Ok(outcome);
    }
    match commit_transaction(&mut tx).await {
        CommitOutcome::Committed => Ok(outcome),
        CommitOutcome::Retry(error)
        | CommitOutcome::Unknown(error)
        | CommitOutcome::Failed(error) => Err(unavailable(error)),
    }
}

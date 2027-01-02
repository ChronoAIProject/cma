//! Pin the runtime and removal victims for Workspace effects.

use super::*;
use cma_am_mongo_primitives::guarded::transition_with_fence_where;
pub(in crate::store) use cma_core_store::workspace_effect_target::effect_runtime_target;
use cma_core_store::workspace_effect_target::prepare_workspace_effect;
use cma_operation_runner::fenced_timeout::remove_workspace_rules::removal_pin_children;
use layer2_core::sandbox::{lifecycle::MajorOpKind, Agent};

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
    if lease.op_kind == MajorOpKind::RemoveWorkspace {
        let children = read_claimed_removal_children(store, claimed, &mut tx)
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
        if !removal_pin_children(&current, &observed, children.is_terminal()) {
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
        doc! {"$set": {"workspace_effect_target": effect.target}},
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

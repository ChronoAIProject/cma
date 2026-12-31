//! Child control admission under an already-fenced Workspace removal transaction.

use super::*;
use crate::store::agent_control_transaction::{delete, restart_publication::RecordedRestart};
use crate::store::agent_log_integrity::TransactionLogError;
use crate::store::agent_log_segments::transaction_scope::StoreScope;
use cma_am_mongo_primitives::guarded::TransitionOutcome;
use cma_core_store::agent_workspace_control::{
    admits_child, child_control_id, child_step, holds_pending, offline_delete_ready,
    offline_failure, pending_kind, removal_current, ChildStep, FailureRoute,
};
use futures_util::{future::BoxFuture, TryFutureExt as _};
use layer2_core::sandbox::store::AgentControlTarget;

impl MongoSandboxStore {
    /// The caller must fence the Sandbox, Workspace lease and exact admitted
    /// victim set before staging any child control in this same scope.
    pub(in crate::store) fn stage_workspace_child_control<'a>(
        &'a self,
        scope: &'a mut TransactionScope<'_>,
        request: ControlRequest,
        workspace_lease: &'a ActiveOpLease,
    ) -> BoxFuture<'a, Result<AgentControlResult, TransactionLogError>> {
        // Box at the shared entry point so polling the cascade does not retain
        // the child-control state machine while Mongo decodes its lineage.
        Box::pin(stage(self, scope, request, workspace_lease).map_err(control_error))
    }
}

async fn stage(
    store: &MongoSandboxStore,
    scope: &mut TransactionScope<'_>,
    request: ControlRequest,
    workspace_lease: &ActiveOpLease,
) -> Result<AgentControlResult, ApplyError> {
    let target = request.target();
    let current = scope.control_snapshot(store, target).await?;
    let workspace = current.workspace.status;
    if !admits_child(target, &current.agent, workspace, workspace_lease) {
        return Err(conflict());
    }
    // Workspace reads do not hydrate the numbered lease. Check the persisted
    // custody in the caller's snapshot, even when the child is already pending.
    let row = scope
        .find_projected(
            &store.workspaces,
            doc! {"_id": target.workspace_id.as_str()},
            doc! {"op_lease": 1},
        )
        .await
        .map_err(ApplyError::Driver)?
        .ok_or_else(conflict)?;
    if !removal_current(control_predecessor(&row)?.1.as_ref(), workspace_lease) {
        return Err(conflict());
    }

    match child_step(&request, &current.sandbox, &current.agent) {
        ChildStep::Pending => {
            pending_lease(&current)?;
            return Ok(AgentControlResult::Existing(current.agent));
        }
        ChildStep::Settle => {
            let lease = pending_lease(&current)?;
            let ControlRequest::Delete(request) = &request else {
                return Err(conflict());
            };
            let finality = qualify_offline_delete(store, scope, &current, true).await?;
            let (deleted, _) = settle_offline_delete(
                store,
                scope,
                &current.agent,
                &lease,
                finality,
                &request.requested_at,
                true,
            )
            .await?;
            return Ok(AgentControlResult::Scheduled(deleted));
        }
        ChildStep::Settled => {
            if !delete::has_settled_agent_delete(&current.row, &current.agent) {
                return Err(conflict());
            }
            return Ok(AgentControlResult::Existing(current.agent));
        }
        ChildStep::Supersede => {
            pending_lease(&current)?;
        }
        ChildStep::Admit => {}
        ChildStep::Refuse => return Err(conflict()),
    }
    let operation_id = child_control_id(workspace_lease, target.agent_id.as_str(), request.kind());
    let operation = ControlOperation::restore(request, operation_id).map_err(ApplyError::Domain)?;
    admit_control(store, &operation, scope, current, true)
        .await
        .map(|(result, _)| result)
}

fn pending_lease(snapshot: &ControlSnapshot) -> Result<ActiveOpLease, ApplyError> {
    let kind = pending_kind(&snapshot.agent).ok_or_else(conflict)?;
    let (_, lease) = control_predecessor(&snapshot.row)?;
    lease
        .filter(|lease| holds_pending(&snapshot.agent, lease, kind))
        .ok_or_else(conflict)
}

pub(super) fn preserve_offline_stop(
    current: &Agent,
    next: &mut Agent,
    at: &str,
) -> Result<(), ApplyError> {
    // A retained, absent runtime proves that the already-admitted Stop is
    // physically final. Preserve its reason when Delete supersedes custody.
    next.stop_reason = Some(current.requested_stop_reason.clone().ok_or_else(conflict)?);
    next.stopped_at = Some(at.into());
    Ok(())
}

pub(super) async fn qualify_offline_delete<'a>(
    store: &MongoSandboxStore,
    scope: &mut TransactionScope<'_>,
    snapshot: &'a ControlSnapshot,
    workspace_control: bool,
) -> Result<delete::ChildDeleteFinality<'a>, ApplyError> {
    if !offline_delete_ready(&snapshot.sandbox, workspace_control) {
        return Err(conflict());
    }
    delete::paused_finality(store, scope, snapshot, workspace_control)
        .await
        .map_err(|error| offline_error(error, workspace_control))
}

pub(super) fn settle_offline_delete<'a>(
    store: &'a MongoSandboxStore,
    scope: &'a mut TransactionScope<'_>,
    agent: &'a Agent,
    lease: &'a ActiveOpLease,
    finality: delete::ChildDeleteFinality<'a>,
    at: &'a str,
    workspace_control: bool,
) -> BoxFuture<'a, Result<(Agent, RecordedRestart), ApplyError>> {
    // Agent control admission still owns the transaction when Delete publishes
    // its retained history. Keep the settlement future off that caller's stack.
    Box::pin(apply_offline_delete(
        store,
        scope,
        agent,
        lease,
        finality,
        at,
        workspace_control,
    ))
}

async fn apply_offline_delete(
    store: &MongoSandboxStore,
    scope: &mut TransactionScope<'_>,
    agent: &Agent,
    lease: &ActiveOpLease,
    finality: delete::ChildDeleteFinality<'_>,
    at: &str,
    workspace_control: bool,
) -> Result<(Agent, RecordedRestart), ApplyError> {
    let target = AgentControlTarget::from(agent);
    let (outcome, history) = store
        .settle_child_delete(scope, &target, lease, finality, at)
        .await
        .map_err(|error| match error {
            TransactionLogError::Domain(error) => offline_error(error, workspace_control),
            TransactionLogError::Driver(error) => ApplyError::Driver(error),
        })?;
    if outcome != TransitionOutcome::Applied {
        return Err(conflict());
    }
    let history = history.ok_or_else(conflict)?;
    let deleted = scope.control_snapshot(store, &target).await?.agent;
    Ok((deleted, history))
}

fn offline_error(error: SandboxStoreError, workspace_control: bool) -> ApplyError {
    // A standalone control keeps its established storage error mapping.
    match (offline_failure(&error, workspace_control), error) {
        (FailureRoute::Conflict, _) => conflict(),
        (FailureRoute::Unavailable, SandboxStoreError::Unavailable(detail)) => {
            ApplyError::Domain(AgentControlStoreError::Unavailable(detail))
        }
        (_, error) => storage_error(error),
    }
}

fn control_error(error: ApplyError) -> TransactionLogError {
    match error {
        ApplyError::Driver(error) => TransactionLogError::Driver(error),
        ApplyError::Domain(error) => match error {
            AgentControlStoreError::NotFound => SandboxStoreError::NotFound,
            AgentControlStoreError::Corrupt(detail) => SandboxStoreError::Corrupt(detail),
            AgentControlStoreError::Unavailable(detail) => SandboxStoreError::Unavailable(detail),
            _ => SandboxStoreError::Conflict,
        }
        .into(),
    }
}

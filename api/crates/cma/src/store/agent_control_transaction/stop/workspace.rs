//! Child control admission under an already-fenced Workspace removal transaction.

use super::*;
use crate::store::agent_control_transaction::{delete, restart_publication::RecordedRestart};
use crate::store::agent_log_integrity::TransactionLogError;
use crate::store::agent_log_segments::transaction_scope::StoreScope;
use cma_am_mongo_primitives::guarded::TransitionOutcome;
use futures_util::{future::BoxFuture, TryFutureExt as _};
use layer2_core::sandbox::{
    lifecycle::OpExecPhase, store::AgentControlTarget, AgentStopReason, SandboxStatus,
    WorkspaceStatus,
};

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
    if current.agent.revision != target.expected_revision
        || current.agent.status != target.expected_status
        || current.workspace.status != WorkspaceStatus::Removing
        || workspace_lease.op_kind != MajorOpKind::RemoveWorkspace
        || workspace_lease.phase != OpExecPhase::Executing
        || !valid_lease(workspace_lease)
    {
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
    if control_predecessor(&row)?.1.as_ref() != Some(workspace_lease) {
        return Err(conflict());
    }

    let status = current.agent.status;
    let stopping =
        matches!(&request, ControlRequest::Stop(stop) if stop.reason == AgentStopReason::Owner);
    let deleting = matches!(&request, ControlRequest::Delete(_));
    if !stopping && !deleting {
        return Err(conflict());
    }
    match (current.sandbox.status, status) {
        (SandboxStatus::Active, AgentStatus::Stopping | AgentStatus::Deleting) => {
            pending_lease(&current)?;
            return Ok(AgentControlResult::Existing(current.agent));
        }
        (SandboxStatus::Paused, AgentStatus::Deleting) if deleting => {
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
        (SandboxStatus::Active | SandboxStatus::Paused, AgentStatus::Deleted) if deleting => {
            if !delete::has_settled_agent_delete(&current.row, &current.agent) {
                return Err(conflict());
            }
            return Ok(AgentControlResult::Existing(current.agent));
        }
        (SandboxStatus::Active, status) if stopping && status.is_live() => {}
        (SandboxStatus::Active, AgentStatus::Stopped | AgentStatus::Failed) if deleting => {}
        (SandboxStatus::Paused, _) if deleting => {
            if status == AgentStatus::Stopping {
                pending_lease(&current)?;
            }
        }
        _ => return Err(conflict()),
    }
    let operation_id = child_control_id(workspace_lease, target.agent_id.as_str(), stopping);
    let operation = ControlOperation::restore(request, operation_id).map_err(ApplyError::Domain)?;
    admit_control(store, &operation, scope, current, true)
        .await
        .map(|(result, _)| result)
}

fn child_control_id(parent: &ActiveOpLease, child: &str, stopping: bool) -> String {
    let action = if stopping {
        "workspace_child_stop"
    } else {
        "workspace_child_delete"
    };
    let key = parent.effect_keys(child).supervisor_operation_key(action);
    format!("ctl_{}", &key.as_str()[..32])
}

fn valid_lease(lease: &ActiveOpLease) -> bool {
    !lease.op_id.is_empty()
        && !lease.owner_member.is_empty()
        && lease.originating_fence() > 0
        && lease.originating_fence() <= lease.op_fence
}

fn pending_lease(snapshot: &ControlSnapshot) -> Result<ActiveOpLease, ApplyError> {
    let kind = match snapshot.agent.status {
        AgentStatus::Stopping if snapshot.agent.requested_stop_reason.is_some() => {
            MajorOpKind::StopAgent
        }
        AgentStatus::Deleting if snapshot.agent.requested_stop_reason.is_none() => {
            MajorOpKind::DeleteAgent
        }
        _ => return Err(conflict()),
    };
    let (_, lease) = control_predecessor(&snapshot.row)?;
    lease
        .filter(|lease| {
            lease.op_kind == kind
                && lease.phase == OpExecPhase::Executing
                && valid_lease(lease)
                && snapshot.agent.operation_lease() == Some(lease)
        })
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
    if workspace_control
        && (snapshot.sandbox.runtime.is_some()
            || snapshot
                .sandbox
                .lifecycle
                .home
                .as_ref()
                .and_then(|home| home.attachment())
                .is_none())
    {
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
    if !workspace_control {
        // Preserve the standalone HTTP control's established storage error mapping.
        return storage_error(error);
    }
    match error {
        SandboxStoreError::Conflict | SandboxStoreError::SandboxNotReady => conflict(),
        SandboxStoreError::Unavailable(detail) => {
            ApplyError::Domain(AgentControlStoreError::Unavailable(detail))
        }
        other => storage_error(other),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn child_controls_keep_their_identity_across_workspace_takeover() {
        let parent = ActiveOpLease::successor(
            None,
            "remove".into(),
            MajorOpKind::RemoveWorkspace,
            "first".into(),
            1,
        )
        .unwrap();
        let takeover = parent.take_over("second".into(), 10_000).unwrap();
        let stop = child_control_id(&parent, "agent-one", true);
        assert_eq!(stop, child_control_id(&takeover, "agent-one", true));
        assert_ne!(stop, child_control_id(&parent, "agent-two", true));
        assert_ne!(stop, child_control_id(&parent, "agent-one", false));
        let successor = ActiveOpLease::successor(
            Some(&takeover),
            "remove-again".into(),
            MajorOpKind::RemoveWorkspace,
            "second".into(),
            20_000,
        )
        .unwrap();
        assert_ne!(stop, child_control_id(&successor, "agent-one", true));
    }
}

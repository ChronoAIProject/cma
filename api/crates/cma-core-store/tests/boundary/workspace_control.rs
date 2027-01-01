//! Child controls of a Workspace removal, with real Agents, leases and homes.
use cma_core_store::{
    agent_control_receipt::{ControlKind, ControlRequest},
    agent_workspace_control::{
        admits_child, child_control_id, child_step, holds_pending, offline_delete_ready,
        offline_failure, pending_kind, removal_current, rules::StorageFailure, storage_failure,
        ChildStep, FailureRoute,
    },
};
use layer2_core::sandbox::{
    lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase},
    store::{AgentControlTarget, AgentDeleteRequest, AgentStopRequest},
    Agent, AgentStatus, AgentStopReason, Sandbox, SandboxHome, SandboxStatus, WorkspaceStatus,
};

const NOW: &str = "2026-09-05T00:30:01Z";

fn stop(agent: &Agent, reason: AgentStopReason) -> ControlRequest {
    ControlRequest::Stop(AgentStopRequest {
        target: AgentControlTarget::from(agent),
        reason,
        requested_at: NOW.into(),
    })
}

fn delete(agent: &Agent) -> ControlRequest {
    ControlRequest::Delete(AgentDeleteRequest {
        target: AgentControlTarget::from(agent),
        requested_at: NOW.into(),
    })
}

fn lease(kind: MajorOpKind, holder: &str) -> ActiveOpLease {
    ActiveOpLease::successor(None, "operation".into(), kind, holder.into(), 1_000).unwrap()
}

fn sandbox(status: SandboxStatus) -> Sandbox {
    let mut sandbox = super::retained_decisions::sandbox();
    sandbox.status = status;
    sandbox
}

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
    let stop = child_control_id(&parent, "agent-one", ControlKind::Stop);
    assert_eq!(
        stop,
        child_control_id(&takeover, "agent-one", ControlKind::Stop)
    );
    assert_ne!(
        stop,
        child_control_id(&parent, "agent-two", ControlKind::Stop)
    );
    assert_ne!(
        stop,
        child_control_id(&parent, "agent-one", ControlKind::Delete)
    );
    let successor = ActiveOpLease::successor(
        Some(&takeover),
        "remove-again".into(),
        MajorOpKind::RemoveWorkspace,
        "second".into(),
        20_000,
    )
    .unwrap();
    assert_ne!(
        stop,
        child_control_id(&successor, "agent-one", ControlKind::Stop)
    );
}

#[test]
fn a_child_control_needs_the_exact_child_and_the_running_removal() {
    let agent = super::retained_decisions::agent();
    let target = AgentControlTarget::from(&agent);
    let removal = lease(MajorOpKind::RemoveWorkspace, "worker");
    let admits = |agent: &Agent, workspace, removal: &ActiveOpLease| {
        admits_child(&target, agent, workspace, removal)
    };
    assert!(admits(&agent, WorkspaceStatus::Removing, &removal));
    for workspace in [
        WorkspaceStatus::Preparing,
        WorkspaceStatus::Ready,
        WorkspaceStatus::Failed,
        WorkspaceStatus::Removed,
    ] {
        assert!(!admits(&agent, workspace, &removal));
    }
    let mut later = agent.clone();
    later.revision += 1;
    assert!(!admits(&later, WorkspaceStatus::Removing, &removal));
    let mut stopping = agent.clone();
    stopping.status = AgentStatus::Stopping;
    assert!(!admits(&stopping, WorkspaceStatus::Removing, &removal));
    let mut unnamed = removal.clone();
    unnamed.op_id.clear();
    let mut unheld = removal.clone();
    unheld.owner_member.clear();
    let mut waiting = removal.clone();
    waiting.phase = OpExecPhase::FencingRollback;
    let foreign = lease(MajorOpKind::StopAgent, "worker");
    for wrong in [unnamed, unheld, waiting, foreign] {
        assert!(!admits(&agent, WorkspaceStatus::Removing, &wrong));
    }

    assert!(removal_current(Some(&removal), &removal));
    let other = lease(MajorOpKind::RemoveWorkspace, "other");
    assert!(!removal_current(Some(&other), &removal));
    assert!(!removal_current(None, &removal));
}

#[test]
fn every_pair_of_statuses_has_one_child_step() {
    let statuses = [
        AgentStatus::Starting,
        AgentStatus::Ready,
        AgentStatus::Working,
        AgentStatus::WaitingApproval,
        AgentStatus::Paused,
        AgentStatus::Restarting,
        AgentStatus::Stopping,
        AgentStatus::Stopped,
        AgentStatus::Failed,
        AgentStatus::Deleting,
        AgentStatus::Deleted,
    ];
    let active = sandbox(SandboxStatus::Active);
    let paused = sandbox(SandboxStatus::Paused);
    let retiring = sandbox(SandboxStatus::Retiring);
    for status in statuses {
        let mut agent = super::retained_decisions::agent();
        agent.status = status;
        let owner = stop(&agent, AgentStopReason::Owner);
        let operator = stop(&agent, AgentStopReason::Operator);
        let delete = delete(&agent);
        let running = matches!(status, AgentStatus::Stopping | AgentStatus::Deleting);
        let expected = match status {
            _ if running => ChildStep::Pending,
            status if status.is_live() => ChildStep::Admit,
            _ => ChildStep::Refuse,
        };
        assert_eq!(child_step(&owner, &active, &agent), expected, "{status:?}");
        let expected = match status {
            _ if running => ChildStep::Pending,
            AgentStatus::Stopped | AgentStatus::Failed => ChildStep::Admit,
            AgentStatus::Deleted => ChildStep::Settled,
            _ => ChildStep::Refuse,
        };
        assert_eq!(child_step(&delete, &active, &agent), expected, "{status:?}");
        let expected = match status {
            AgentStatus::Deleting => ChildStep::Settle,
            AgentStatus::Deleted => ChildStep::Settled,
            AgentStatus::Stopping => ChildStep::Supersede,
            _ => ChildStep::Admit,
        };
        assert_eq!(child_step(&delete, &paused, &agent), expected, "{status:?}");
        assert_eq!(child_step(&owner, &paused, &agent), ChildStep::Refuse);
        for sandbox in [&active, &paused, &retiring] {
            assert_eq!(child_step(&operator, sandbox, &agent), ChildStep::Refuse);
        }
        assert_eq!(child_step(&delete, &retiring, &agent), ChildStep::Refuse);
    }
}

#[test]
fn a_running_control_belongs_to_its_agent() {
    let mut agent = super::retained_decisions::agent();
    assert_eq!(pending_kind(&agent), None);
    agent.status = AgentStatus::Stopping;
    agent.requested_stop_reason = None;
    assert_eq!(pending_kind(&agent), None);
    agent.requested_stop_reason = Some(AgentStopReason::Owner);
    assert_eq!(pending_kind(&agent), Some(ControlKind::Stop));
    agent.status = AgentStatus::Deleting;
    assert_eq!(pending_kind(&agent), None);
    agent.requested_stop_reason = None;
    assert_eq!(pending_kind(&agent), Some(ControlKind::Delete));

    let running = lease(MajorOpKind::DeleteAgent, "worker");
    let kind = ControlKind::Delete;
    assert!(!holds_pending(&agent, &running, kind));
    agent.hydrate_operation_lease(Some(running.clone()));
    assert!(holds_pending(&agent, &running, kind));
    assert!(!holds_pending(&agent, &running, ControlKind::Stop));
    let mut changed = running.clone();
    changed.lease_until_ms += 1;
    assert!(!holds_pending(&agent, &changed, kind));
    // An Agent without the operation, or with another one, does not hold what the row runs.
    let mut free = agent.clone();
    free.hydrate_operation_lease(None);
    assert!(!holds_pending(&free, &running, kind));
    free.hydrate_operation_lease(Some(changed));
    assert!(!holds_pending(&free, &running, kind));
    let mut waiting = running;
    waiting.phase = OpExecPhase::FencingRollback;
    agent.hydrate_operation_lease(Some(waiting.clone()));
    assert!(!holds_pending(&agent, &waiting, kind));
}

#[test]
fn an_offline_delete_needs_an_attached_home_without_a_runtime() {
    let bare = sandbox(SandboxStatus::Paused);
    assert!(!offline_delete_ready(&bare, true));
    assert!(offline_delete_ready(&bare, false));

    let mut home: SandboxHome = serde_json::from_value(serde_json::json!({
        "request": {
            "volume_id": "home_test", "sandbox_id": "sbx_lifecycle",
            "policy": {"storage_class": "standard", "capacity_gib": 10,
                "template_name": "base", "template_generation": "v1"}
        }
    }))
    .unwrap();
    home.receipt = Some(layer3_adapter::HomeVolumeReceipt {
        native_authority: None,
        volume_id: "home_test".into(),
        request_sha256: home.request.computed_sha256(),
        storage_reference: "pvc-fixture".into(),
        storage_generation: "uid-fixture".into(),
    });
    let mut attached = bare;
    attached.lifecycle.home = Some(Box::new(home));
    assert!(offline_delete_ready(&attached, true));
    let mut released = attached.clone();
    released.lifecycle.home.as_mut().unwrap().released = true;
    assert!(!offline_delete_ready(&released, true));
    attached.runtime = Some(
        serde_json::from_value(serde_json::json!({
            "runtime_id": "runtime-abc", "runtime_version": "v4",
            "bound_at": "2026-09-05T00:00:00Z"
        }))
        .unwrap(),
    );
    assert!(!offline_delete_ready(&attached, true));
    assert!(offline_delete_ready(&attached, false));
}

#[test]
fn a_removal_names_only_a_conflict_or_an_unavailable_store() {
    // The three errors that a removal can tell apart. Every other error is a storage failure.
    let named = [
        ("Conflict", StorageFailure::Conflict, FailureRoute::Conflict),
        (
            "SandboxNotReady",
            StorageFailure::SandboxNotReady,
            FailureRoute::Conflict,
        ),
        (
            "Unavailable",
            StorageFailure::Unavailable,
            FailureRoute::Unavailable,
        ),
    ];
    let errors = super::store_errors::every_store_error();
    assert_eq!(errors.len(), 35);
    for (name, error) in errors {
        let (kind, route) = named.iter().find(|(known, ..)| *known == name).map_or(
            (StorageFailure::Other, FailureRoute::Storage),
            |(_, kind, route)| (*kind, *route),
        );
        assert_eq!(storage_failure(&error), kind, "{name}");
        assert_eq!(offline_failure(&error, true), route, "{name}");
        assert_eq!(
            offline_failure(&error, false),
            FailureRoute::Storage,
            "{name}"
        );
    }
}

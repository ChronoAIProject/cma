use cma_sandbox_domain::admission::{
    classify_request as admit, AdmissionDecision, AdmissionRequest, AdmissionState,
};
use cma_sandbox_domain::status::{AgentStatus, SandboxStatus, WorkspaceStatus};
use AdmissionDecision::*;
use AdmissionRequest::*;

const UPDATE: AdmissionRequest<'static> = Update {
    target_image: "image-b",
};

// Expand the grouped rows and columns so each state/request pair has its own test.
macro_rules! row {
    ($row:ident, $sandbox:ident, $agent:ident, $workspace:ident, $update:expr; $($case:ident: $request:expr => $expected:ident),+ $(,)?) => {
        mod $row {
            use super::*;
            use AgentStatus::$agent as TargetAgent;
            use WorkspaceStatus::$workspace as TargetWorkspace;

            $(
                #[test]
                fn $case() {
                    let state = AdmissionState {
                        in_flight_update_target: $update,
                        ..AdmissionState::new(SandboxStatus::$sandbox)
                    };
                    assert_eq!(admit(state, $request), $expected);
                }
            )+
        }
    };
}

row!(provisioning, Provisioning, Starting, Preparing, None;
    turn: Turn(TargetAgent) => Admit,
    pause: Pause => Conflict409,
    revive: Revive => Conflict409,
    update: UPDATE => Conflict409,
    stop_agent: StopAgent(TargetAgent) => Preempt,
    restart_agent: RestartAgent(TargetAgent) => Conflict409,
    delete_agent: DeleteAgent(TargetAgent) => Preempt,
    remove_workspace: RemoveWorkspace(TargetWorkspace) => Preempt,
    retire: Retire => Preempt,
);

row!(active, Active, Ready, Ready, None;
    turn: Turn(TargetAgent) => Admit,
    pause: Pause => Admit,
    revive: Revive => Idempotent,
    update: UPDATE => Admit,
    stop_agent: StopAgent(TargetAgent) => Admit,
    restart_agent: RestartAgent(TargetAgent) => Conflict409,
    delete_agent: DeleteAgent(TargetAgent) => Conflict409,
    remove_workspace: RemoveWorkspace(TargetWorkspace) => Admit,
    retire: Retire => Admit,
);

row!(pausing, Pausing, Paused, Ready, None;
    turn: Turn(TargetAgent) => Admit,
    pause: Pause => Idempotent,
    revive: Revive => Conflict409,
    update: UPDATE => Conflict409,
    stop_agent: StopAgent(TargetAgent) => Conflict409,
    restart_agent: RestartAgent(TargetAgent) => Conflict409,
    delete_agent: DeleteAgent(TargetAgent) => Preempt,
    remove_workspace: RemoveWorkspace(TargetWorkspace) => Preempt,
    retire: Retire => Preempt,
);

row!(paused, Paused, Paused, Ready, None;
    turn: Turn(TargetAgent) => Admit,
    pause: Pause => Idempotent,
    revive: Revive => Admit,
    update: UPDATE => Admit,
    stop_agent: StopAgent(TargetAgent) => Conflict409,
    restart_agent: RestartAgent(TargetAgent) => Conflict409,
    delete_agent: DeleteAgent(TargetAgent) => Admit,
    remove_workspace: RemoveWorkspace(TargetWorkspace) => Admit,
    retire: Retire => Admit,
);

row!(reviving, Reviving, Paused, Ready, Some("image-b");
    turn: Turn(TargetAgent) => Admit,
    pause: Pause => Conflict409,
    revive: Revive => Idempotent,
    update: UPDATE => Idempotent,
    stop_agent: StopAgent(TargetAgent) => Conflict409,
    restart_agent: RestartAgent(TargetAgent) => Conflict409,
    delete_agent: DeleteAgent(TargetAgent) => Preempt,
    remove_workspace: RemoveWorkspace(TargetWorkspace) => Preempt,
    retire: Retire => Preempt,
);

row!(rotating, Rotating, Paused, Ready, Some("image-b");
    turn: Turn(TargetAgent) => Admit,
    pause: Pause => Conflict409,
    revive: Revive => Idempotent,
    update: UPDATE => Idempotent,
    stop_agent: StopAgent(TargetAgent) => Conflict409,
    restart_agent: RestartAgent(TargetAgent) => Conflict409,
    delete_agent: DeleteAgent(TargetAgent) => Preempt,
    remove_workspace: RemoveWorkspace(TargetWorkspace) => Preempt,
    retire: Retire => Preempt,
);

row!(retiring, Retiring, Deleted, Removed, None;
    turn: Turn(TargetAgent) => Gone410,
    pause: Pause => Gone410,
    revive: Revive => Gone410,
    update: UPDATE => Gone410,
    stop_agent: StopAgent(TargetAgent) => Gone410,
    restart_agent: RestartAgent(TargetAgent) => Gone410,
    delete_agent: DeleteAgent(TargetAgent) => Idempotent,
    remove_workspace: RemoveWorkspace(TargetWorkspace) => Idempotent,
    retire: Retire => Idempotent,
);

row!(failed, Failed, Failed, Failed, None;
    turn: Turn(TargetAgent) => Conflict409,
    pause: Pause => Conflict409,
    revive: Revive => Conflict409,
    update: UPDATE => Conflict409,
    stop_agent: StopAgent(TargetAgent) => Conflict409,
    restart_agent: RestartAgent(TargetAgent) => Conflict409,
    delete_agent: DeleteAgent(TargetAgent) => Admit,
    remove_workspace: RemoveWorkspace(TargetWorkspace) => Admit,
    retire: Retire => Admit,
);

row!(retired, Retired, Deleted, Removed, None;
    turn: Turn(TargetAgent) => Gone410,
    pause: Pause => Gone410,
    revive: Revive => Gone410,
    update: UPDATE => Gone410,
    stop_agent: StopAgent(TargetAgent) => Gone410,
    restart_agent: RestartAgent(TargetAgent) => Gone410,
    delete_agent: DeleteAgent(TargetAgent) => Idempotent,
    remove_workspace: RemoveWorkspace(TargetWorkspace) => Idempotent,
    retire: Retire => Idempotent,
);

#[test]
fn active_update_requires_no_working_turn() {
    let state = AdmissionState {
        has_working_agent: true,
        ..AdmissionState::new(SandboxStatus::Active)
    };
    assert_eq!(admit(state, UPDATE), Conflict409);
    assert_eq!(admit(state, Pause), Admit);
}

#[test]
fn plain_revive_rejects_update_without_admitted_target() {
    let state = AdmissionState::new(SandboxStatus::Reviving);
    assert_eq!(admit(state, UPDATE), Conflict409);
}

#[test]
fn reviving_rejects_different_followup_target() {
    let state = AdmissionState {
        in_flight_update_target: Some("image-c"),
        ..AdmissionState::new(SandboxStatus::Reviving)
    };
    assert_eq!(admit(state, UPDATE), Conflict409);
}

#[test]
fn rotating_rejects_different_target() {
    let state = AdmissionState {
        in_flight_update_target: Some("image-c"),
        ..AdmissionState::new(SandboxStatus::Rotating)
    };
    assert_eq!(admit(state, UPDATE), Conflict409);
}

#[test]
fn scheduled_followup_reserves_the_target_after_revive() {
    let state = AdmissionState {
        in_flight_update_target: Some("image-b"),
        ..AdmissionState::new(SandboxStatus::Active)
    };
    assert_eq!(admit(state, UPDATE), Idempotent);
    assert_eq!(
        admit(
            state,
            Update {
                target_image: "image-c"
            }
        ),
        Conflict409
    );
}

#[test]
fn active_sandbox_allows_starting_agent_to_queue_or_be_preempted() {
    let state = AdmissionState::new(SandboxStatus::Active);
    assert_eq!(admit(state, Turn(AgentStatus::Starting)), Admit);
    assert_eq!(admit(state, StopAgent(AgentStatus::Starting)), Preempt);
    assert_eq!(admit(state, DeleteAgent(AgentStatus::Starting)), Preempt);
    assert_eq!(
        admit(state, RestartAgent(AgentStatus::Starting)),
        Conflict409
    );
}

#[test]
fn reviving_sandbox_allows_only_starting_agent_stop_preemption() {
    let state = AdmissionState::new(SandboxStatus::Reviving);
    assert_eq!(admit(state, StopAgent(AgentStatus::Starting)), Preempt);
    for agent in [
        AgentStatus::Paused,
        AgentStatus::Ready,
        AgentStatus::Working,
        AgentStatus::WaitingApproval,
        AgentStatus::Stopping,
        AgentStatus::Stopped,
        AgentStatus::Restarting,
    ] {
        assert_eq!(admit(state, StopAgent(agent)), Conflict409);
    }
}

#[test]
fn busy_agent_admits_turn_and_stop() {
    let state = AdmissionState::new(SandboxStatus::Active);
    for agent in [AgentStatus::Working, AgentStatus::WaitingApproval] {
        assert_eq!(admit(state, Turn(agent)), Admit);
        assert_eq!(admit(state, StopAgent(agent)), Admit);
    }
}

#[test]
fn active_agent_with_a_working_turn_must_stop_before_deletion() {
    let state = AdmissionState {
        has_working_agent: true,
        ..AdmissionState::new(SandboxStatus::Active)
    };
    assert_eq!(admit(state, DeleteAgent(AgentStatus::Working)), Conflict409);
    assert_eq!(admit(state, Retire), Admit);
}

#[test]
fn active_agent_waiting_for_approval_must_stop_before_deletion() {
    let state = AdmissionState::new(SandboxStatus::Active);
    assert_eq!(
        admit(state, DeleteAgent(AgentStatus::WaitingApproval)),
        Conflict409
    );
}

#[test]
fn stopped_agent_can_be_deleted_while_parent_is_active() {
    let state = AdmissionState::new(SandboxStatus::Active);
    assert_eq!(admit(state, DeleteAgent(AgentStatus::Stopped)), Admit);
}

#[test]
fn stopped_agent_can_restart_while_parent_is_active() {
    let state = AdmissionState::new(SandboxStatus::Active);
    assert_eq!(admit(state, RestartAgent(AgentStatus::Stopped)), Admit);
    assert_eq!(admit(state, Turn(AgentStatus::Stopped)), Conflict409);
    assert_eq!(admit(state, StopAgent(AgentStatus::Stopped)), Idempotent);
    assert_eq!(
        admit(
            AdmissionState::new(SandboxStatus::Paused),
            RestartAgent(AgentStatus::Stopped)
        ),
        Conflict409
    );
}

#[test]
fn in_flight_agent_controls_have_distinct_preemption_rules() {
    let state = AdmissionState::new(SandboxStatus::Active);
    assert_eq!(
        admit(state, RestartAgent(AgentStatus::Restarting)),
        Conflict409
    );
    assert_eq!(admit(state, StopAgent(AgentStatus::Stopping)), Idempotent);
    assert_eq!(
        admit(state, StopAgent(AgentStatus::Restarting)),
        Conflict409
    );
    assert_eq!(
        admit(state, RestartAgent(AgentStatus::Stopping)),
        Conflict409
    );
    assert_eq!(admit(state, DeleteAgent(AgentStatus::Restarting)), Preempt);
    assert_eq!(
        admit(state, DeleteAgent(AgentStatus::Stopping)),
        Conflict409
    );
}

#[test]
fn delete_takes_over_an_unfinished_stop_only_under_a_paused_parent() {
    for sandbox in [
        SandboxStatus::Provisioning,
        SandboxStatus::Active,
        SandboxStatus::Pausing,
        SandboxStatus::Reviving,
        SandboxStatus::Rotating,
        SandboxStatus::Failed,
    ] {
        assert_eq!(
            admit(
                AdmissionState::new(sandbox),
                DeleteAgent(AgentStatus::Stopping)
            ),
            Conflict409,
            "{sandbox:?}"
        );
    }
    assert_eq!(
        admit(
            AdmissionState::new(SandboxStatus::Paused),
            DeleteAgent(AgentStatus::Stopping)
        ),
        Preempt
    );
}

#[test]
fn destructive_retries_on_children_reuse_the_existing_removal() {
    let state = AdmissionState::new(SandboxStatus::Active);
    for agent in [AgentStatus::Deleting, AgentStatus::Deleted] {
        assert_eq!(admit(state, DeleteAgent(agent)), Idempotent);
        assert_eq!(admit(state, Turn(agent)), Gone410);
        assert_eq!(admit(state, StopAgent(agent)), Gone410);
        assert_eq!(admit(state, RestartAgent(agent)), Gone410);
    }
    for workspace in [WorkspaceStatus::Removing, WorkspaceStatus::Removed] {
        assert_eq!(admit(state, RemoveWorkspace(workspace)), Idempotent);
    }
}

#[test]
fn state_constructor_keeps_status_and_absent_defaults() {
    const STATE: AdmissionState<'static> = AdmissionState::new(SandboxStatus::Rotating);
    assert_eq!(
        STATE,
        AdmissionState {
            sandbox: SandboxStatus::Rotating,
            in_flight_update_target: None,
            has_working_agent: false,
        },
    );
}

#[test]
fn retirement_precedes_child_and_update_classification() {
    for sandbox in [SandboxStatus::Retiring, SandboxStatus::Retired] {
        let state = AdmissionState {
            sandbox,
            in_flight_update_target: Some("image-b"),
            has_working_agent: true,
        };
        for agent in [
            AgentStatus::Starting,
            AgentStatus::Working,
            AgentStatus::Deleted,
        ] {
            assert_eq!(admit(state, DeleteAgent(agent)), Idempotent);
            for request in [Turn(agent), StopAgent(agent), RestartAgent(agent)] {
                assert_eq!(admit(state, request), Gone410);
            }
        }
        for workspace in [
            WorkspaceStatus::Preparing,
            WorkspaceStatus::Ready,
            WorkspaceStatus::Removed,
        ] {
            assert_eq!(admit(state, RemoveWorkspace(workspace)), Idempotent);
        }
        for request in [Pause, Revive, UPDATE] {
            assert_eq!(admit(state, request), Gone410);
        }
    }
}

#[test]
fn update_replay_requires_exact_pinned_image() {
    for sandbox in [
        SandboxStatus::Active,
        SandboxStatus::Reviving,
        SandboxStatus::Rotating,
    ] {
        let state = AdmissionState {
            sandbox,
            in_flight_update_target: Some("Image-é"),
            has_working_agent: true,
        };
        assert_eq!(
            admit(
                state,
                Update {
                    target_image: "Image-é"
                }
            ),
            Idempotent
        );
        for target_image in ["image-é", "Image-é ", "Image-e\u{301}", ""] {
            assert_eq!(admit(state, Update { target_image }), Conflict409);
        }
    }
}

#[test]
fn destructive_requests_use_the_parent_transition_boundary() {
    for (sandbox, expected) in [
        (SandboxStatus::Provisioning, Preempt),
        (SandboxStatus::Active, Admit),
        (SandboxStatus::Pausing, Preempt),
        (SandboxStatus::Paused, Admit),
        (SandboxStatus::Reviving, Preempt),
        (SandboxStatus::Rotating, Preempt),
        (SandboxStatus::Failed, Admit),
    ] {
        let state = AdmissionState::new(sandbox);
        for request in [
            Retire,
            DeleteAgent(AgentStatus::Stopped),
            RemoveWorkspace(WorkspaceStatus::Ready),
        ] {
            assert_eq!(admit(state, request), expected);
        }
    }
}

#[test]
fn failed_sandbox_refuses_turns_for_live_agents() {
    let failed = AdmissionState::new(SandboxStatus::Failed);
    let paused = AdmissionState::new(SandboxStatus::Paused);
    for agent in [
        AgentStatus::Starting,
        AgentStatus::Ready,
        AgentStatus::Working,
        AgentStatus::WaitingApproval,
        AgentStatus::Paused,
    ] {
        assert_eq!(admit(failed, Turn(agent)), Conflict409, "{agent:?}");
        assert_eq!(admit(paused, Turn(agent)), Admit, "{agent:?}");
    }
}

#[test]
fn paused_update_keeps_priority_over_pinned_target_and_live_work() {
    for has_working_agent in [false, true] {
        for in_flight_update_target in [None, Some("image-b"), Some("image-c")] {
            let state = AdmissionState {
                sandbox: SandboxStatus::Paused,
                in_flight_update_target,
                has_working_agent,
            };
            assert_eq!(
                admit(state, UPDATE),
                Admit,
                "target {in_flight_update_target:?}, working Agent {has_working_agent}"
            );
        }
    }
}

use cma_sandbox_ops::agent_worker::scoped_control_rules::{
    scoped_agent_control_claim_matches, scoped_agent_control_slot_matches, stop_delete_cutoff,
    stop_delete_parent_action, AgentControlKind, AgentControlLineage, StopDeleteParent,
};

#[test]
fn control_claim_binds_original_lineage_and_intent() {
    use AgentControlKind::{Delete, Restart, Stop};
    let live = |owner, status| AgentControlLineage {
        owner,
        sandbox: "sandbox",
        workspace: "workspace",
        worktree: "tree",
        status,
    };
    for (kind, status) in [
        (Stop, "stopping"),
        (Restart, "restarting"),
        (Delete, "deleting"),
    ] {
        assert!(scoped_agent_control_claim_matches(
            live("owner", status),
            live("owner", status),
            kind,
        ));
        assert!(!scoped_agent_control_claim_matches(
            live("other", status),
            live("owner", status),
            kind,
        ));
    }
    assert!(!scoped_agent_control_claim_matches(
        live("owner", "stopping"),
        live("owner", "stopping"),
        Restart,
    ));
}

#[test]
fn executing_control_requires_its_exact_slot_and_fence() {
    assert!(scoped_agent_control_slot_matches(
        "agent", "agent", 3, 3, true
    ));
    assert!(!scoped_agent_control_slot_matches(
        "other", "agent", 3, 3, true
    ));
    assert!(!scoped_agent_control_slot_matches(
        "agent", "agent", 3, 2, true
    ));
    assert!(!scoped_agent_control_slot_matches(
        "agent", "agent", 3, 3, false
    ));
}

#[test]
fn stop_and_delete_use_their_own_parent_authority() {
    use AgentControlKind::{Delete, Stop};
    use StopDeleteParent::{AwaitQuiescence, Dispatch, Superseded};

    assert_eq!(
        stop_delete_parent_action(Stop, "removing", "provisioning"),
        Dispatch
    );
    assert_eq!(
        stop_delete_parent_action(Stop, "preparing", "paused"),
        Superseded
    );
    assert_eq!(
        stop_delete_parent_action(Stop, "ready", "paused"),
        AwaitQuiescence
    );
    assert_eq!(
        stop_delete_parent_action(Delete, "preparing", "active"),
        Dispatch
    );
    assert_eq!(
        stop_delete_parent_action(Delete, "ready", "provisioning"),
        AwaitQuiescence
    );
}

#[test]
fn numbered_control_preserves_the_original_cutoff_boundary() {
    assert_eq!(stop_delete_cutoff(true, 6, 7, 5), 7);
    assert_eq!(stop_delete_cutoff(true, 7, 7, 9), 9);
    assert_eq!(stop_delete_cutoff(false, 6, 7, 9), 9);
}

#[test]
fn control_targets_only_the_bound_runtime_and_worktree() {
    use cma_sandbox_ops::agent_worker::scoped_control_rules::{
        scoped_agent_control_context_matches, scoped_agent_control_home_matches,
        AgentControlContext, AgentControlTarget,
    };

    let expected = || AgentControlTarget {
        runtime: "runtime",
        boot: "boot",
        generation: 4,
        workspace_name: "workspace",
        worktree_name: "tree",
        agent: "agent",
    };
    let observed = |boot, generation, slot| AgentControlContext {
        runtime: Some(("runtime", boot, generation)),
        workspace_name: "workspace",
        worktree_name: "tree",
        agent: slot,
    };
    assert!(scoped_agent_control_context_matches(
        expected(),
        observed(Some("boot"), Some(4), Some("agent")),
    ));
    for changed in [
        observed(Some("other-boot"), Some(4), Some("agent")),
        observed(Some("boot"), Some(3), Some("agent")),
        observed(Some("boot"), Some(4), None),
    ] {
        assert!(!scoped_agent_control_context_matches(expected(), changed));
    }
    assert!(scoped_agent_control_home_matches("home", Some("home")));
    assert!(!scoped_agent_control_home_matches("home", Some("other")));
    assert!(!scoped_agent_control_home_matches("home", None));
}

#[test]
fn binding_requires_runtime_then_original_home() {
    use cma_sandbox_ops::agent_worker::scoped_control_rules::{
        scoped_control_binding, scoped_control_retained_binding, AgentControlBinding,
        AgentControlContext, AgentControlTarget,
    };

    let check = |runtime, home| {
        scoped_control_binding(
            &AgentControlTarget {
                runtime: "runtime",
                boot: "boot",
                generation: 3,
                workspace_name: "workspace",
                worktree_name: "worktree",
                agent: "agent",
            },
            &AgentControlContext {
                runtime: Some((runtime, Some("boot"), Some(3))),
                workspace_name: "workspace",
                worktree_name: "worktree",
                agent: Some("agent"),
            },
            "home",
            home,
        )
    };
    assert_eq!(check("foreign", None), AgentControlBinding::Refused);
    assert_eq!(
        check("foreign", Some(Some("home"))),
        AgentControlBinding::Refused
    );
    assert_eq!(check("runtime", None), AgentControlBinding::ReadHome);
    assert_eq!(check("runtime", Some(None)), AgentControlBinding::Refused);
    assert_eq!(
        check("runtime", Some(Some("foreign"))),
        AgentControlBinding::Refused
    );
    assert_eq!(
        check("runtime", Some(Some("home"))),
        AgentControlBinding::Matched
    );
    let target = AgentControlTarget {
        runtime: "runtime",
        boot: "boot",
        generation: 3,
        workspace_name: "workspace",
        worktree_name: "worktree",
        agent: "agent",
    };
    let mut actual = AgentControlContext {
        runtime: Some(("foreign", Some("boot"), Some(3))),
        workspace_name: "workspace",
        worktree_name: "worktree",
        agent: Some("agent"),
    };
    assert!(!scoped_control_retained_binding(
        &target,
        &actual,
        "home",
        || {
            panic!("a foreign runtime must not read Home");
        }
    ));
    actual.runtime = Some(("runtime", Some("boot"), Some(3)));
    let reads = std::cell::Cell::new(0);
    assert!(scoped_control_retained_binding(
        &target,
        &actual,
        "home",
        || {
            reads.set(reads.get() + 1);
            Some("home".into())
        }
    ));
    assert_eq!(reads.get(), 1);
}

#[test]
fn restart_route_keeps_fencing_and_cutoff_order() {
    use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};
    use cma_sandbox_ops::agent_worker::scoped_control_rules::{
        scoped_restart_route, ScopedAgentControlRoute,
    };
    use ScopedAgentControlRoute::*;

    let restart = |phase, now| scoped_restart_route(MajorOpKind::RestartAgent, phase, now, 100, 10);
    assert_eq!(
        restart(OpExecPhase::FencingRollback, None),
        ExistingRestartRollback
    );
    assert_eq!(
        restart(OpExecPhase::FencingRollback, Some(200)),
        ExistingRestartRollback
    );
    assert_eq!(restart(OpExecPhase::Executing, None), ReadRestartClock);
    assert_eq!(restart(OpExecPhase::Executing, Some(89)), Restart);
    assert_eq!(
        restart(OpExecPhase::Executing, Some(90)),
        ReserveRestartRollback
    );
    assert_eq!(
        restart(OpExecPhase::Executing, Some(91)),
        ReserveRestartRollback
    );
    assert_eq!(
        scoped_restart_route(
            MajorOpKind::StopAgent,
            OpExecPhase::Executing,
            Some(90),
            100,
            10
        ),
        StopOrDelete
    );
    assert_eq!(
        scoped_restart_route(
            MajorOpKind::DeleteAgent,
            OpExecPhase::Executing,
            None,
            100,
            10
        ),
        StopOrDelete
    );
}

#[test]
fn restart_rollback_bounds_reservation_and_stop() {
    use cma_operation_runner::fenced_timeout::RollbackCause;
    use cma_sandbox_ops::agent_worker::restart_rules::{
        restart_reservation_retry, restart_stop_window, RestartReservationRetry, RestartStopWindow,
    };

    let route = |cause, superseded, clock| {
        restart_reservation_retry(cause, superseded, 10_000, 4_000, clock)
    };
    assert_eq!(
        route(RollbackCause::Deadline, true, None),
        RestartReservationRetry::ReadStoreClock
    );
    assert_eq!(
        route(RollbackCause::Deadline, false, None),
        RestartReservationRetry::Return
    );
    assert_eq!(
        route(RollbackCause::EffectRefused, true, None),
        RestartReservationRetry::Return
    );
    for (server_now, expected) in [
        (3_999, RestartReservationRetry::Return),
        (4_000, RestartReservationRetry::Wait(2_001)),
        (5_999, RestartReservationRetry::Wait(2)),
        (6_000, RestartReservationRetry::Return),
        (6_001, RestartReservationRetry::Return),
    ] {
        assert_eq!(
            route(RollbackCause::Deadline, true, Some(server_now)),
            expected
        );
    }

    assert_eq!(
        restart_stop_window(101, 101, 0),
        RestartStopWindow::AwaitQuiescence
    );
    assert_eq!(
        restart_stop_window(101, 100, 1_000_000),
        RestartStopWindow::Custody(1)
    );
    assert_eq!(
        restart_stop_window(101, 100, 999_999),
        RestartStopWindow::Configured
    );
    assert_eq!(
        restart_stop_window(i64::MAX, i64::MIN, u128::MAX),
        RestartStopWindow::Custody(i64::MAX as u64)
    );
}

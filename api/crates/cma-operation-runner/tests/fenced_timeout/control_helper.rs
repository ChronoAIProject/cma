use cma_operation_runner::fenced_timeout::control_helper_rules::*;
use cma_operation_runner::fenced_timeout::stop_settlement_rules::StopReason;
use cma_sandbox_domain::{
    first_message_shape::FirstMessageDelivery,
    lease::{ActiveOpLease, MajorOpKind, OpExecPhase},
    status::{AgentStatus, SandboxStatus, WorkspaceStatus},
};

#[test]
fn claim_and_slot_refuse_mismatched_authority() {
    let identity = || ControlAgentIdentity {
        owner: "owner",
        sandbox: "sandbox",
        workspace: "workspace",
        worktree: "tree",
        status: AgentStatus::Stopping,
    };
    assert!(control_claim_matches(
        identity(),
        identity(),
        MajorOpKind::StopAgent
    ));
    assert!(!control_claim_matches(
        identity(),
        identity(),
        MajorOpKind::RestartAgent
    ));
    let foreign = ControlAgentIdentity {
        worktree: "other",
        ..identity()
    };
    assert!(!control_claim_matches(
        identity(),
        foreign,
        MajorOpKind::StopAgent
    ));
    assert!(control_slot_matches(
        "agent",
        9,
        OpExecPhase::Executing,
        Some(("agent", 9))
    ));
    assert!(!control_slot_matches(
        "agent",
        9,
        OpExecPhase::Executing,
        Some(("agent", 8))
    ));
    assert!(!control_slot_matches(
        "agent",
        9,
        OpExecPhase::FencingRollback,
        Some(("agent", 9))
    ));
    assert!(!control_slot_matches(
        "agent",
        9,
        OpExecPhase::Executing,
        None
    ));
}

#[test]
fn receiver_checks_the_original_home_before_parent_status() {
    use ControlReceiverStep::*;
    let expected = ControlReceiver {
        workspace: "workspace",
        worktree: "tree",
        agent: "agent",
        runtime: "runtime",
        boot: "boot",
        generation: 4,
        home: "home",
    };
    let mut observed = ObservedControlReceiver {
        workspace: "workspace",
        worktree: "tree",
        assigned_agent: Some("agent"),
        runtime: Some(("runtime", Some("boot"), Some(4))),
        home: None,
        workspace_status: WorkspaceStatus::Removing,
        sandbox_status: SandboxStatus::Active,
    };
    assert_eq!(control_receiver(&expected, &observed), ReadHome);
    observed.home = Some(Some("other"));
    assert_eq!(control_receiver(&expected, &observed), Superseded);
    observed.home = Some(Some("home"));
    assert_eq!(control_receiver(&expected, &observed), Proceed);
    observed.sandbox_status = SandboxStatus::Paused;
    assert_eq!(control_receiver(&expected, &observed), AwaitingQuiescence);
    observed.workspace_status = WorkspaceStatus::Preparing;
    assert_eq!(control_receiver(&expected, &observed), Superseded);
}

#[test]
fn lease_watch_and_normalized_agent_preserve_custody_order() {
    let original = ActiveOpLease::successor(
        None,
        "stop".into(),
        MajorOpKind::StopAgent,
        "member".into(),
        100,
    )
    .unwrap();
    let mut renewed = original.clone();
    renewed.lease_until_ms += 50;
    assert_eq!(confirmed_control_lease(&original, None), Some(&original));
    assert_eq!(confirmed_control_lease(&original, Some(None)), None);
    assert_eq!(
        confirmed_control_lease(&original, Some(Some(&renewed))),
        Some(&renewed)
    );
    assert_eq!(
        confirmed_control_lease(&renewed, Some(Some(&original))),
        None
    );
    assert!(!renewed_control_agent(
        Some(&original),
        &original,
        Some(&renewed),
        &0,
        &0,
        |_, _| panic!("comparison precedes custody")
    ));
    assert!(renewed_control_agent(
        Some(&renewed),
        &original,
        Some(&original),
        &7,
        &7,
        i32::eq
    ));
    assert!(!renewed_control_agent(
        Some(&renewed),
        &original,
        None,
        &7,
        &8,
        i32::eq
    ));
}

#[test]
fn stop_entry_requires_an_idle_agent_and_exact_snapshot() {
    let stop = MajorOpKind::StopAgent;
    let phase = OpExecPhase::Executing;
    let stopping = AgentStatus::Stopping;
    let lease = ActiveOpLease::successor(None, "stop".into(), stop, "member".into(), 100).unwrap();
    assert!(!owner_stop_entry(stop, phase, stopping, Some(7), true));
    assert!(!owner_stop_entry(stop, phase, stopping, None, false));
    assert!(owner_stop_entry(stop, phase, stopping, None, true));
    assert!(!undispatched_stop_entry(
        true,
        stopping,
        4,
        5,
        Some(&lease),
        &lease,
        |_, _| panic!("compare changed revision")
    ));
    assert!(!undispatched_stop_entry(
        true,
        stopping,
        5,
        5,
        None,
        &lease,
        ActiveOpLease::eq
    ));
    assert!(undispatched_stop_entry(
        true,
        stopping,
        5,
        5,
        Some(&lease),
        &lease,
        ActiveOpLease::eq
    ));
}

#[test]
fn owner_stop_settles_only_the_captured_turn_and_orders_logs() {
    let stop = Some(MajorOpKind::StopAgent);
    assert_eq!(
        owner_turn(
            AgentStatus::Stopping,
            Some(StopReason::Other),
            stop,
            Some(3)
        ),
        None
    );
    assert_eq!(
        owner_turn(
            AgentStatus::Stopping,
            Some(StopReason::Owner),
            stop,
            Some(3)
        ),
        Some(3)
    );
    assert!(!interrupted_first_message(
        FirstMessageDelivery::Completed,
        Some(3),
        3
    ));
    assert!(!interrupted_first_message(
        FirstMessageDelivery::ExecutionObserved,
        Some(3),
        4
    ));
    assert!(interrupted_first_message(
        FirstMessageDelivery::ExecutionObserved,
        Some(3),
        3
    ));
    assert!(matches!(
        owner_stop_logs(Some((3, 11u8)), None),
        OwnerStopLogs::SettleFirst {
            turn: 3,
            interrupted: 11
        }
    ));
    assert!(matches!(
        owner_stop_logs(Some((3, 11u8)), Some(Some(15))),
        OwnerStopLogs::Publish {
            interruption: 11,
            following_message: Some(15)
        }
    ));
    assert!(matches!(
        owner_stop_logs(None, Some(Some(15u8))),
        OwnerStopLogs::Empty
    ));
}

#[test]
fn stop_acknowledgement_retains_original_nonblank_conversation() {
    use StopAcknowledgementStep::*;
    assert!(matches!(
        stop_acknowledgement_step(None::<u8>, Some(true), None),
        Refuse
    ));
    assert!(matches!(
        stop_acknowledgement_step(Some(4), None, None),
        CheckReceipt(4)
    ));
    assert!(matches!(
        stop_acknowledgement_step(Some(4), Some(false), None),
        Refuse
    ));
    assert!(matches!(
        stop_acknowledgement_step(Some(4), Some(true), None),
        ReadConversation
    ));
    assert!(matches!(
        stop_acknowledgement_step(Some(4), Some(true), Some(Some((" ", "")))),
        Refuse
    ));
    assert!(matches!(
        stop_acknowledgement_step(Some(4), Some(true), Some(Some((" id ", "id")))),
        Retain(" id ")
    ));
}

#[test]
fn tracking_retains_the_exact_watch() {
    assert!(matches!(
        control_tracking(None::<&u8>, Some(Ok::<u8, u8>(8))),
        ControlTracking::Untracked
    ));
    assert!(matches!(
        control_tracking(Some(&3u8), None::<Result<u8, u8>>),
        ControlTracking::Track(&3)
    ));
    assert!(matches!(
        control_tracking(Some(&3u8), Some(Ok::<u8, u8>(8))),
        ControlTracking::Tracked(8)
    ));
    assert!(matches!(
        control_tracking(Some(&3u8), Some(Err::<u8, u8>(8))),
        ControlTracking::Refused
    ));
}

#[test]
fn restart_requires_the_original_fence_and_source() {
    let restarting = AgentStatus::Restarting;
    let restart = MajorOpKind::RestartAgent;
    assert!(!restart_request_lease(
        restart,
        OpExecPhase::Executing,
        9,
        0
    ));
    assert!(!restart_request_lease(
        restart,
        OpExecPhase::Executing,
        9,
        10
    ));
    assert!(restart_request_lease(restart, OpExecPhase::Executing, 9, 7));
    assert!(matches!(
        claimed_restart_source(
            restarting,
            restart,
            Some(&3u8),
            Some(true),
            Some(""),
            Some(true)
        ),
        ClaimedRestartSource::Refuse
    ));
    assert!(matches!(
        claimed_restart_source(
            restarting,
            restart,
            Some(&3u8),
            Some(true),
            Some("id"),
            None
        ),
        ClaimedRestartSource::CheckPredecessor(&3)
    ));
    assert!(matches!(
        claimed_restart_source(
            restarting,
            restart,
            Some(&3u8),
            Some(true),
            Some("id"),
            Some(true)
        ),
        ClaimedRestartSource::Confirmed(&3)
    ));
}

#[test]
fn restart_work_carries_actual_records_in_order() {
    let lease = ActiveOpLease::successor(
        None,
        "restart".into(),
        MajorOpKind::RestartAgent,
        "member".into(),
        100,
    )
    .unwrap();
    let mut facts = ClaimedRestartObservations {
        acceptance: Some(Some(&3u8)),
        lease: Some(Some(&lease)),
        source: Some(None::<&u8>),
        open: Some(Some(&4u8)),
        ledger: Some(true),
    };
    assert!(matches!(
        claimed_restart_work(AgentStatus::Restarting, Some(&7u8), &facts),
        ClaimedRestartWork::Conflict
    ));
    assert!(matches!(
        claimed_restart_work(AgentStatus::Restarting, None::<&u8>, &facts),
        ClaimedRestartWork::Corrupt
    ));
    facts.source = Some(Some(&5u8));
    assert!(
        matches!(claimed_restart_work(AgentStatus::Restarting, None::<&u8>, &facts), ClaimedRestartWork::Confirmed(&3, held, Some(&4)) if held == &lease)
    );
}

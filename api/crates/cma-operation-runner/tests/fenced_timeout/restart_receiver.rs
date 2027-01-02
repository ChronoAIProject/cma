use cma_operation_runner::fenced_timeout::{
    restart_receiver_rules::*, stop_agent_rules::StopReply,
};
use cma_sandbox_domain::{
    lease::{MajorOpKind, OpExecPhase},
    status::{SandboxStatus, WorkspaceStatus, WorktreeStatus},
};

#[test]
fn reconnect_preserves_the_reply_conversation() {
    assert_eq!(restart_receipt_variant::<u8, u8>(Ok(7)), Some(7));
    assert_eq!(restart_receipt_variant::<u8, u8>(Err(7)), None);
    assert!(restart_reconnected("retained", Some("retained")));
    assert!(!restart_reconnected("retained", Some("foreign")));
    assert!(!restart_reconnected("retained", None));
}

#[test]
fn runtime_and_rollback_require_the_original_parents() {
    let inspect = |flight, cached| {
        restart_runtime_read(
            SandboxStatus::Active,
            flight,
            WorkspaceStatus::Ready,
            WorktreeStatus::Ready,
            cached,
        )
    };
    assert!(matches!(inspect(Some(&1), Some(&2)), RuntimeRead::Refuse));
    assert!(matches!(inspect(None, Some(&2)), RuntimeRead::Inspect(&2)));
    assert!(matches!(inspect(None, None), RuntimeRead::Fetch));
    let observation = Some((Some("boot"), Some(5)));
    let rollback =
        |checkout, home| rollback_runtime("boot", 5, 7, observation, checkout, "home", home);
    assert_eq!(rollback(6, None), RollbackRuntimeStep::Refuse);
    assert_eq!(rollback(7, None), RollbackRuntimeStep::ReadHome);
    assert_eq!(rollback(7, Some(None)), RollbackRuntimeStep::Refuse);
    assert_eq!(
        rollback(7, Some(Some("other"))),
        RollbackRuntimeStep::Refuse
    );
    assert_eq!(
        rollback(7, Some(Some("home"))),
        RollbackRuntimeStep::Proceed
    );
}

#[test]
fn rollback_reply_preserves_stale_timeout_and_exact_evidence() {
    assert!(matches!(
        rollback_stop_reply::<u8, u8>(StopReply::StaleFence),
        RollbackStopAction::Stale
    ));
    assert!(matches!(
        rollback_stop_reply::<u8, u8>(StopReply::TimedOut),
        RollbackStopAction::WarnTimeout
    ));
    assert!(matches!(
        rollback_stop_reply::<u8, u8>(StopReply::Accepted(7)),
        RollbackStopAction::Validate(7)
    ));
    assert!(matches!(
        rollback_stop_reply::<u8, u8>(StopReply::Failed(8)),
        RollbackStopAction::WarnFailure(8)
    ));
}

#[test]
fn relay_requires_live_writer_attachment_and_original_incarnation() {
    let writer = || RelayWriter {
        kind: MajorOpKind::RestartAgent,
        phase: OpExecPhase::Executing,
        until_ms: 20,
        deadline_ms: 25,
        operation: "restart",
        fence: 7,
        origin: 5,
    };
    let pin = || RelayPin {
        operation: "restart",
        fence: 7,
        origin: 5,
    };
    assert!(!relay_writer(writer(), pin(), 7, 20));
    assert!(!relay_writer(writer(), pin(), 6, 19));
    assert!(relay_writer(writer(), pin(), 7, 19));
    let allows = |pinned, workspace, generation, resume| {
        relay_attachment(
            pinned,
            &7u8,
            u8::eq,
            true,
            workspace,
            "tree",
            Some("boot"),
            generation,
            "boot",
            5,
            resume,
            "id",
        )
    };
    assert!(!allows(&8u8, Some("tree"), Some(5), Some("id")));
    assert!(!allows(&7u8, Some("other"), Some(5), Some("id")));
    assert!(!allows(&7u8, Some("tree"), Some(4), Some("id")));
    assert!(!allows(&7u8, Some("tree"), Some(5), None));
    assert!(allows(&7u8, Some("tree"), Some(5), Some("id")));
    assert_eq!(relay_predecessor(1), RelayPredecessor::Refuse);
    assert_eq!(relay_predecessor(2), RelayPredecessor::Original);
    assert_eq!(relay_predecessor(5), RelayPredecessor::Numbered(4));
    assert!(!relay_retained(
        Some((false, &7u8, Some("id"), Some("boot"))),
        &7,
        u8::eq,
        Some("id"),
        Some("boot")
    ));
    assert!(!relay_retained(
        Some((true, &7u8, Some("id"), Some("old"))),
        &7,
        u8::eq,
        Some("id"),
        Some("boot")
    ));
    assert!(relay_retained(
        Some((true, &7u8, Some("id"), Some("boot"))),
        &7,
        u8::eq,
        Some("id"),
        Some("boot")
    ));
}

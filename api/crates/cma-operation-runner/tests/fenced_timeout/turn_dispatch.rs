use cma_operation_runner::fenced_timeout::turn_dispatch_rules::*;
use cma_operation_runner::fenced_timeout::turn_rules::{
    ApprovalWait, BindDecision, BindGateStep, BindLog, ObservedOperation, ProposedBind,
};

#[test]
fn absent_closed_and_resolved_approvals_never_wait() {
    let pending = ApprovalWait {
        started_at_ms: Some(1),
        resolved: false,
    };
    let resolved = ApprovalWait {
        started_at_ms: Some(1),
        resolved: true,
    };
    let registered = ApprovalWait {
        started_at_ms: None,
        resolved: false,
    };
    assert!(!turn_external_approval_wait(true, None));
    assert!(!turn_external_approval_wait(true, Some(&[])));
    assert!(!turn_external_approval_wait(false, Some(&[pending])));
    assert!(!turn_external_approval_wait(
        true,
        Some(&[registered, resolved])
    ));
    assert!(turn_external_approval_wait(
        true,
        Some(&[resolved, pending, registered])
    ));
}

#[test]
fn memory_uses_the_last_start_in_log_order() {
    assert_eq!(turn_latest_started(&[]), None);
    assert_eq!(turn_latest_started(&[None, None]), None);
    assert_eq!(
        turn_latest_started(&[Some(9), None, Some(3), None]),
        Some(3)
    );
    assert_eq!(turn_latest_started(&[None, Some(0)]), Some(0));
}

#[test]
fn personal_dispatch_preserves_the_exact_policy_error() {
    use PersonalPolicy::*;
    assert_eq!(turn_personal_policy::<u32>(None), Conflict);
    assert_eq!(turn_personal_policy::<u32>(Some(Ok(false))), Conflict);
    assert_eq!(turn_personal_policy::<u32>(Some(Ok(true))), ReadCommand);
    assert_eq!(turn_personal_policy(Some(Err(7u32))), Corrupt(7));
}

#[test]
fn authority_precedes_the_missing_claim_and_keeps_the_namespace() {
    use BindGateStep::*;
    for authority in [
        b"binding:".as_slice(),
        b"guild-launch:grant",
        b"binding:grant",
    ] {
        assert_eq!(turn_dispatch_claim(authority, false, false), Authorization);
        assert_eq!(turn_dispatch_claim(authority, false, true), Authorization);
        assert_eq!(turn_dispatch_claim(authority, true, false), Invalid);
        assert_eq!(turn_dispatch_claim(authority, true, true), ValidateClaim);
    }
    for authority in [
        b"binding".as_slice(),
        b"guild-launch",
        b"other:binding:",
        b"",
    ] {
        assert_eq!(turn_dispatch_claim(authority, false, false), Invalid);
        assert_eq!(turn_dispatch_claim(authority, false, true), ValidateClaim);
    }
}

#[test]
fn unfinished_first_message_requires_the_live_bound_trigger() {
    use FirstPermission::*;
    assert_eq!(turn_first_permission(None, false, None), Admit);
    assert_eq!(turn_first_permission(Some(true), false, Some(false)), Admit);
    assert_eq!(
        turn_first_permission(Some(false), false, Some(true)),
        Refuse
    );
    assert_eq!(
        turn_first_permission(Some(false), true, None),
        VerifyTrigger
    );
    assert_eq!(
        turn_first_permission(Some(false), true, Some(false)),
        Refuse
    );
    assert_eq!(turn_first_permission(Some(false), true, Some(true)), Admit);
}

#[test]
fn only_a_control_requires_the_original_live_target() {
    let live = ProposedBind {
        last_sequence: 3,
        mutation_generation: 6,
        appended_at: "fence",
        current_turn: Some(5),
        next_turn: Some(5),
        target: Some(5),
        operation: ObservedOperation {
            sequence: 4,
            turn: 5,
            generation: 6,
            dispatch_fenced: true,
        },
        fenced_at: "fence",
        starts_turn: false,
    };
    let stale = ProposedBind {
        target: Some(4),
        ..live
    };
    let input = 2u8;
    let metadata = 3u16;
    let decision = 4u32;
    for (order, predecessor) in [
        (DispatchOrder::Append, None),
        (DispatchOrder::AfterTurn(Some(7)), Some(7)),
        (DispatchOrder::AfterTurn(None), None),
        (DispatchOrder::AfterLatestTurn(8), None),
        (DispatchOrder::InterruptAfterTurn(9), None),
    ] {
        assert!(matches!(
            turn_dispatch_action::<u8, u16, u32>(DispatchCommand::Message(&input, order, &metadata), stale),
            DispatchAction::Message(&2, after, &3) if after == predecessor
        ));
    }
    assert!(matches!(
        turn_dispatch_action::<u8, u16, u32>(DispatchCommand::Steer(&input), live),
        DispatchAction::Steer(&2)
    ));
    assert!(matches!(
        turn_dispatch_action::<u8, u16, u32>(DispatchCommand::Interrupt, live),
        DispatchAction::Interrupt
    ));
    assert!(matches!(
        turn_dispatch_action::<u8, u16, u32>(DispatchCommand::Answer("request", &decision), live),
        DispatchAction::Answer("request", &4)
    ));
    for command in [
        DispatchCommand::Steer(&input),
        DispatchCommand::Interrupt,
        DispatchCommand::Answer("request", &decision),
    ] {
        assert!(matches!(
            turn_dispatch_action::<u8, u16, u32>(command, stale),
            DispatchAction::Refuse(BindDecision::WrongTurn)
        ));
    }
    let exhausted = ProposedBind {
        last_sequence: u64::MAX,
        ..stale
    };
    assert!(matches!(
        turn_dispatch_action::<u8, u16, u32>(DispatchCommand::Interrupt, exhausted),
        DispatchAction::Refuse(BindDecision::Corrupt)
    ));
}

#[test]
fn dispatch_logs_keep_exact_slot_and_approval_evidence() {
    let fence = BindLog::Fence {
        sequence: 1,
        expected: 1,
        kind: "send",
        expected_kind: "send",
        fenced: true,
    };
    let start = BindLog::Start {
        turn: 2,
        expected: 2,
        model: Some("model"),
        expected_model: "model",
        origin: Some("command:1"),
        expected_origin: "command:1",
    };
    let answer = BindLog::Answer {
        approval: "id",
        expected: "id",
        decision: "allow",
        expected_decision: "allow",
    };
    let wrong = BindLog::Answer {
        approval: "id",
        expected: "id",
        decision: "deny",
        expected_decision: "allow",
    };
    assert!(turn_dispatch_log(DispatchLog::Fence(Some(fence))));
    assert!(turn_dispatch_log(DispatchLog::Start(Some(start))));
    assert!(!turn_dispatch_log(DispatchLog::Fence(Some(start))));
    assert!(!turn_dispatch_log(DispatchLog::Start(None)));
    assert!(!turn_dispatch_log(DispatchLog::Answer(&[
        Some(fence),
        Some(wrong)
    ])));
    assert!(turn_dispatch_log(DispatchLog::Answer(&[
        None,
        Some(wrong),
        Some(answer)
    ])));
}

#[test]
fn task_intent_replaces_only_the_supplied_acceptance() {
    let previous = Some(7u64);
    assert!(matches!(
        turn_dispatch_task::<_, u32>(&previous, None),
        DispatchTask::Keep(&Some(7))
    ));
    assert!(matches!(
        turn_dispatch_task(&previous, Some(&3u32)),
        DispatchTask::Bind(&3)
    ));
    assert!(matches!(
        turn_dispatch_task::<_, u32>(&None::<u64>, None),
        DispatchTask::Keep(&None)
    ));
}

#[test]
fn only_delivery_releases_a_fresh_message() {
    use DispatchDelivery::*;
    assert!(!turn_dispatch_pending(&[]));
    assert!(!turn_dispatch_pending(&[Delivered, Delivered]));
    for pending in [Queued, Fenced, RecoveryRequired] {
        assert!(turn_dispatch_pending(&[Delivered, pending, Delivered]));
    }
}

#[test]
fn dispatch_retains_repeated_text_and_metadata_in_order() {
    let rows = [Some("a"), None, Some("a"), Some("b")];
    assert_eq!(turn_dispatch_records(&rows), ["a", "a", "b"]);
    assert!(turn_dispatch_records::<u64>(&[None]).is_empty());
    let first = (5u64, "key");
    let last = (4u64, "other");
    assert_eq!(
        turn_dispatch_records(&[None, Some(first), Some(last)]),
        [first, last]
    );
}

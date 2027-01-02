use cma_operation_runner::fenced_timeout::turn_dispatch_rules::*;
use cma_operation_runner::fenced_timeout::turn_rules::{
    ApprovalWait, BindDecision, BindGateStep, BindLog, ObservedOperation, ProposedBind,
    turn_bind_result, turn_waiting_at, turn_log_result,
};
use vstd::prelude::*;

verus! {

pub fn check_turn_external_approval_wait() {
    let rows = [
        ApprovalWait { started_at_ms: None, resolved: false },
        ApprovalWait { started_at_ms: Some(3), resolved: true },
        ApprovalWait { started_at_ms: Some(4), resolved: false },
    ];
    proof! { assert(turn_waiting_at(rows@, 2)); }
    let waiting = turn_external_approval_wait(true, Some(&rows));
    let closed = turn_external_approval_wait(false, Some(&rows));
    let absent = turn_external_approval_wait(true, None);
    let quiet = turn_external_approval_wait(true, Some(&[]));
    assert(waiting && !closed && !absent && !quiet); // checks turn_external_approval_wait_result with turn_dispatch_client::check_turn_external_approval_wait in fenced_timeout::turn_dispatch::absent_closed_and_resolved_approvals_never_wait
}

pub fn check_turn_latest_started() {
    let entries = [Some(9u64), None, Some(3u64), None];
    proof! {
        assert(entries@.len() == 4);
        assert(entries@[2] == Some(3u64) && entries@[3] is None);
    }
    let latest = turn_latest_started(&entries);
    let missing = turn_latest_started(&[None, None]);
    let empty = turn_latest_started(&[]);
    assert(latest == Some(3u64) && missing is None && empty is None); // checks turn_latest_started_result with turn_dispatch_client::check_turn_latest_started in fenced_timeout::turn_dispatch::memory_uses_the_last_start_in_log_order
}

pub fn check_turn_personal_policy() {
    let missing = turn_personal_policy::<u32>(None);
    let rejected = turn_personal_policy::<u32>(Some(Ok(false)));
    let allowed = turn_personal_policy::<u32>(Some(Ok(true)));
    let failure = turn_personal_policy::<u32>(Some(Err(7u32)));
    assert(missing is Conflict && rejected is Conflict && allowed is ReadCommand && failure == PersonalPolicy::Corrupt(7u32)); // checks turn_personal_policy_result with turn_dispatch_client::check_turn_personal_policy in fenced_timeout::turn_dispatch::personal_dispatch_preserves_the_exact_policy_error
}

pub fn check_turn_dispatch_claim() {
    let binding = turn_dispatch_claim(b"binding:", false, false);
    let guild = turn_dispatch_claim(b"guild-launch:", false, true);
    let allowed = turn_dispatch_claim(b"binding:", true, true);
    let missing = turn_dispatch_claim(b"binding:", true, false);
    let ordinary = turn_dispatch_claim(b"binding", false, true);
    assert(binding is Authorization && guild is Authorization && allowed is ValidateClaim && missing is Invalid && ordinary is ValidateClaim); // checks turn_dispatch_claim_result with turn_dispatch_client::check_turn_dispatch_claim in fenced_timeout::turn_dispatch::authority_precedes_the_missing_claim_and_keeps_the_namespace
}

pub fn check_turn_first_permission() {
    let absent = turn_first_permission(None, false, None);
    let terminal = turn_first_permission(Some(true), false, Some(false));
    let missing = turn_first_permission(Some(false), false, Some(true));
    let verify = turn_first_permission(Some(false), true, None);
    let stale = turn_first_permission(Some(false), true, Some(false));
    let present = turn_first_permission(Some(false), true, Some(true));
    assert(absent is Admit && terminal is Admit && missing is Refuse && verify is VerifyTrigger && stale is Refuse && present is Admit); // checks turn_first_permission_result with turn_dispatch_client::check_turn_first_permission in fenced_timeout::turn_dispatch::unfinished_first_message_requires_the_live_bound_trigger
}

pub fn check_turn_dispatch_action() {
    let live = ProposedBind {
        last_sequence: 3, mutation_generation: 6, appended_at: "fence",
        current_turn: Some(5), next_turn: Some(5), target: Some(5),
        operation: ObservedOperation { sequence: 4, turn: 5, generation: 6, dispatch_fenced: true },
        fenced_at: "fence", starts_turn: false,
    };
    let stale = ProposedBind { target: Some(4), ..live };
    proof! {
        assert(turn_bind_result(live, BindDecision::Bind));
        assert(turn_bind_result(stale, BindDecision::WrongTurn));
    }
    let input = 2u8;
    let metadata = 3u16;
    let decision = 4u32;
    let message = turn_dispatch_action::<u8, u16, u32>(
        DispatchCommand::Message(&input, DispatchOrder::AfterTurn(Some(7)), &metadata), stale,
    );
    let other = turn_dispatch_action::<u8, u16, u32>(
        DispatchCommand::Message(&input, DispatchOrder::AfterLatestTurn(8), &metadata), stale,
    );
    let steer = turn_dispatch_action::<u8, u16, u32>(DispatchCommand::Steer(&input), live);
    let stop = turn_dispatch_action::<u8, u16, u32>(DispatchCommand::Interrupt, live);
    let answer = turn_dispatch_action::<u8, u16, u32>(DispatchCommand::Answer("id", &decision), live);
    let refused = turn_dispatch_action::<u8, u16, u32>(DispatchCommand::Interrupt, stale);
    let ghost exact = message == DispatchAction::Message(&input, Some(7), &metadata)
        && other == DispatchAction::Message(&input, None, &metadata)
        && steer == DispatchAction::Steer(&input)
        && stop is Interrupt && answer == DispatchAction::Answer("id", &decision)
        && refused == DispatchAction::Refuse(BindDecision::WrongTurn);
    assert(exact); // checks turn_dispatch_action_result with turn_dispatch_client::check_turn_dispatch_action in fenced_timeout::turn_dispatch::only_a_control_requires_the_original_live_target
}

pub fn check_turn_dispatch_log() {
    let fence = BindLog::Fence {
        sequence: 1, expected: 1, kind: "send", expected_kind: "send", fenced: true,
    };
    let start = BindLog::Start {
        turn: 2, expected: 2, model: Some("model"), expected_model: "model",
        origin: Some("command:1"), expected_origin: "command:1",
    };
    let answer = BindLog::Answer {
        approval: "id", expected: "id", decision: "allow", expected_decision: "allow",
    };
    let rows = [None, Some(fence), Some(answer)];
    proof! {
        assert(turn_log_result(fence, true));
        assert(turn_log_result(start, true));
        assert(turn_log_result(answer, true));
        assert(recorded_answer(rows@[2]));
        assert(has_recorded_answer(rows@));
    }
    let first = turn_dispatch_log(DispatchLog::Fence(Some(fence)));
    let second = turn_dispatch_log(DispatchLog::Start(Some(start)));
    let wrong = turn_dispatch_log(DispatchLog::Fence(Some(start)));
    let missing = turn_dispatch_log(DispatchLog::Start(None));
    let found = turn_dispatch_log(DispatchLog::Answer(&rows));
    let absent = turn_dispatch_log(DispatchLog::Answer(&[]));
    proof! {
        assert(turn_dispatch_log_result(DispatchLog::Fence(Some(fence)), first));
        assert(turn_dispatch_log_result(DispatchLog::Start(Some(start)), second));
        assert(turn_dispatch_log_result(DispatchLog::Fence(Some(start)), wrong));
        assert(turn_dispatch_log_result(DispatchLog::Start(None), missing));
        assert(turn_dispatch_log_result(DispatchLog::Answer(&rows), found));
        assert(turn_dispatch_log_result(DispatchLog::Answer(&[]), absent));
    }
    assert(first && second && !wrong && !missing && found && !absent); // checks turn_dispatch_log_result with turn_dispatch_client::check_turn_dispatch_log in fenced_timeout::turn_dispatch::dispatch_logs_keep_exact_slot_and_approval_evidence
}

pub fn check_turn_dispatch_task() {
    let previous = Some(7u64);
    let intent = 3u32;
    let keep = turn_dispatch_task::<_, u32>(&previous, None);
    let bind = turn_dispatch_task(&previous, Some(&intent));
    assert(keep == DispatchTask::Keep(&previous) && bind == DispatchTask::Bind(&intent)); // checks turn_dispatch_task_result with turn_dispatch_client::check_turn_dispatch_task in fenced_timeout::turn_dispatch::task_intent_replaces_only_the_supplied_acceptance
}

pub fn check_turn_dispatch_pending() {
    let queue = [DispatchDelivery::Delivered, DispatchDelivery::RecoveryRequired];
    proof! { assert(queue@[1] is RecoveryRequired); }
    let blocked = turn_dispatch_pending(&queue);
    let clear = turn_dispatch_pending(&[DispatchDelivery::Delivered]);
    let empty = turn_dispatch_pending(&[]);
    assert(blocked && !clear && !empty); // checks turn_dispatch_pending_result with turn_dispatch_client::check_turn_dispatch_pending in fenced_timeout::turn_dispatch::only_delivery_releases_a_fresh_message
}

pub fn check_turn_dispatch_records() {
    let rows = [Some(4u64), None, Some(4u64), Some(2u64)];
    proof! {
        reveal_with_fuel(dispatch_record_prefix, 5);
        assert(dispatch_record_prefix(rows@, 4) == seq![4u64, 4u64, 2u64]);
    }
    let kept = turn_dispatch_records(&rows);
    let empty = turn_dispatch_records::<u64>(&[None]);
    assert(kept@ == seq![4u64, 4u64, 2u64] && empty@ == Seq::<u64>::empty()); // checks turn_dispatch_records_result with turn_dispatch_client::check_turn_dispatch_records in fenced_timeout::turn_dispatch::dispatch_retains_repeated_text_and_metadata_in_order
}
}

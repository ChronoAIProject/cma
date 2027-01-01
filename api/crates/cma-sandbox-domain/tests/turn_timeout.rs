use cma_runtime_wire::prompt_identity::PromptIdentity;
use cma_sandbox_domain::agent_log_records::{AgentLogKind, ExternalApprovalResolution};
use cma_sandbox_domain::status::AgentStatus;
use cma_sandbox_domain::turn_timeout::approval::event_rules::{
    already_published, history_follows, same_outcome, wait_outcome, ApprovalView, ObservedWait,
};
use cma_sandbox_domain::turn_timeout::approval::waits::{
    approval_budget_valid, approval_operation_valid, bound_operation, consumed_wait_ms,
    episode_end_ms, later, next_wait, pending_effect, registration, resolution_effect,
    service_time, ApprovalOperation, BudgetClock, PendingEffect, PendingReceipt, Registration,
    ResolutionEffect, ResolutionReceipt,
};
use cma_sandbox_domain::turn_timeout::approval::{
    ApprovalBudget, ApprovalClockBounds, ApprovalLimits, ApprovalOperationBinding,
    ApprovalResolution, PendingApprovalReceipt, ResolvedApprovalReceipt,
};
use cma_sandbox_domain::turn_timeout::identity::{
    active_timeout_turn, same_incarnation, AgentIncarnation, ObservedTurn, TimeoutTurn,
};
use cma_sandbox_domain::turn_timeout::state::{
    approval_awaited, approval_for_change, approval_window_matches, expired_timeout,
    state_after_approval_change, state_after_resolution, superseded_timeout,
    timeout_blocks_dispatch, timeout_state_valid, ApprovalWindow, TimeoutDisposition, TimeoutState,
};
use cma_sandbox_domain::turn_timeout::stored_forms::{
    cause_form, disposition_form, effect_form, resolution_form, stored_cause, stored_disposition,
    stored_effect, stored_resolution,
};
use cma_sandbox_domain::turn_timeout::{
    TimeoutEffectState, TurnTimeout, TurnTimeoutBinding, TurnTimeoutCause, TurnTimeoutError,
};
use cma_types::ids::{AgentCommandId, AgentId};
use serde_json::{json, Value};

const ACTION: &str = "712993f5-ce84-4605-91f9-1f61a9b644ab";
const PROMPT: &str =
    "cma-prompt-v1-4c5646e5067aa7e634fd701accae467f13d40c1a25ac52b30c2d011ff2006867";

fn binding() -> TurnTimeoutBinding {
    TurnTimeoutBinding {
        agent_id: AgentId("agt_1".into()),
        creation_key: "key".into(),
        creation_fingerprint: "a".repeat(64),
        command_id: AgentCommandId("cmd_1".into()),
        turn_sequence: 9,
        operation_sequence: 5,
        runtime_generation: 4,
        runtime_boot: "B".repeat(32),
        conversation_id: "conversation".into(),
        prompt_id: PROMPT.into(),
    }
}

fn operation_binding(id: &str) -> ApprovalOperationBinding {
    ApprovalOperationBinding {
        operation_id: id.into(),
        model_attempt_id: "attempt-1".into(),
        provider: "external".into(),
        authority_digest: "c".repeat(64),
    }
}

fn pending(id: &str, revision: u64, created: i64, expires: i64) -> PendingApprovalReceipt {
    PendingApprovalReceipt {
        binding: operation_binding(id),
        review_id: "review-1".into(),
        revision,
        created_at_ms: created,
        expires_at_ms: expires,
    }
}

fn resolved(id: &str, revision: u64, at: i64, how: ApprovalResolution) -> ResolvedApprovalReceipt {
    ResolvedApprovalReceipt {
        binding: operation_binding(id),
        revision,
        resolved_at_ms: at,
        resolution: how,
    }
}

fn limits(episode_ms: i64, total_ms: i64) -> ApprovalLimits {
    ApprovalLimits {
        episode_ms,
        total_ms,
    }
}

fn clock(offset_min_ms: i64, offset_max_ms: i64) -> ApprovalClockBounds {
    ApprovalClockBounds {
        offset_min_ms,
        offset_max_ms,
        valid_until_ms: 900_000,
    }
}

fn budget_clock() -> BudgetClock {
    BudgetClock {
        episode_ms: 1_000,
        total_ms: 1_500,
        offset_min_ms: -10,
        offset_max_ms: 20,
        valid_until_ms: 9_000,
        admitted_at_ms: 100,
        observed_at_ms: 5_000,
    }
}

fn operation(id: &str, start: Option<i64>, end: Option<i64>) -> ApprovalOperation {
    ApprovalOperation {
        binding: operation_binding(id),
        registered_at_ms: 100,
        revision: start.map_or(0, |_| 1),
        receipt_sha256: start.map(|_| "d".repeat(64)),
        review_id: start.map(|_| "review-1".into()),
        started_at_ms: start,
        expires_at_ms: start.map(|_| 8_000),
        ended_at_ms: end,
        resolution: end.map(|_| ApprovalResolution::Approved),
    }
}

fn state(cause: TurnTimeoutCause, disposition: TimeoutDisposition) -> TimeoutState {
    TimeoutState {
        cause,
        revision: 5,
        waiting_since_ms: 1_000,
        deadline_at_ms: 3_000,
        observed_at_ms: 2_000,
        disposition,
    }
}

const TERMINAL: TimeoutDisposition = TimeoutDisposition::Terminal {
    committed_at_ms: 3_000,
    effect: TimeoutEffectState::Unknown,
};

#[test]
fn state_changes_keep_the_original_order_and_times() {
    use TimeoutDisposition::{Armed, Dormant, Superseded};
    use TurnTimeoutCause::{ApprovalBudget as Budget, ApprovalDenied, ServiceDeadline};
    for (disposition, armed, open, bare, retained) in [
        (Dormant, false, true, false, false),
        (Armed, true, true, false, false),
        (TERMINAL, false, false, true, true),
        (Superseded, false, false, false, true),
    ] {
        assert_eq!(
            (disposition.is_armed(), disposition.is_open()),
            (armed, open)
        );
        assert_eq!(timeout_blocks_dispatch(disposition, None), bare);
        assert_eq!(timeout_blocks_dispatch(disposition, Some(0)), bare);
        assert_eq!(timeout_blocks_dispatch(disposition, Some(1)), retained);
        assert_eq!(approval_awaited(disposition, Some(true)), open);
        assert!(!approval_awaited(disposition, Some(false)));
        assert!(!approval_awaited(disposition, None));
    }

    let armed = state(ServiceDeadline, Armed);
    assert_eq!(
        expired_timeout(armed, 4, 3_000),
        Err(TurnTimeoutError::Conflict)
    );
    assert_eq!(
        expired_timeout(armed, 5, 2_999),
        Err(TurnTimeoutError::NotDue)
    );
    let expired = expired_timeout(armed, 5, 3_000).unwrap();
    assert_eq!((expired.revision, expired.observed_at_ms), (6, 3_000));
    assert_eq!(expired.disposition, TERMINAL);
    let late = TimeoutState {
        observed_at_ms: 4_000,
        ..armed
    };
    assert_eq!(expired_timeout(late, 5, 1).unwrap().observed_at_ms, 4_000);
    for closed in [Dormant, TERMINAL, Superseded] {
        let state = state(ServiceDeadline, closed);
        assert_eq!(
            expired_timeout(state, 5, 9_000),
            Err(TurnTimeoutError::Conflict)
        );
    }
    let last = TimeoutState {
        revision: u64::MAX,
        ..armed
    };
    assert_eq!(
        expired_timeout(last, u64::MAX, 3_000),
        Err(TurnTimeoutError::Invalid)
    );
    assert_eq!(
        superseded_timeout(last, u64::MAX),
        Err(TurnTimeoutError::Invalid)
    );
    for open in [Dormant, Armed] {
        let before = state(Budget, open);
        let after = superseded_timeout(before, 5).unwrap();
        let expected = TimeoutState {
            revision: 6,
            disposition: Superseded,
            ..before
        };
        assert_eq!(after, expected);
        assert_eq!(
            superseded_timeout(before, 6),
            Err(TurnTimeoutError::Conflict)
        );
        assert_eq!(approval_for_change(before, 5, Some(7)), Ok(7));
        assert_eq!(
            approval_for_change(before, 5, None::<u8>),
            Err(TurnTimeoutError::Conflict)
        );
        assert_eq!(
            approval_for_change(before, 4, Some(7)),
            Err(TurnTimeoutError::Conflict)
        );
    }
    assert_eq!(
        superseded_timeout(expired, 6),
        Err(TurnTimeoutError::Conflict)
    );
    assert_eq!(
        approval_for_change(state(ApprovalDenied, Armed), 5, Some(7)),
        Err(TurnTimeoutError::Conflict)
    );

    let window = |since_ms, deadline_ms| ApprovalWindow {
        since_ms,
        deadline_ms,
    };
    let dormant = state(Budget, Dormant);
    let none = window(None, None);
    assert_eq!(
        state_after_approval_change(dormant, true, none, 2_000),
        Ok(dormant)
    );
    let moved = state_after_approval_change(dormant, true, none, 2_001).unwrap();
    assert_eq!((moved.revision, moved.observed_at_ms), (6, 2_001));
    assert_eq!((moved.deadline_at_ms, moved.disposition), (3_000, Dormant));
    let waiting = state_after_approval_change(dormant, false, window(Some(1_500), Some(2_500)), 1);
    let waiting = waiting.unwrap();
    assert_eq!(
        (waiting.waiting_since_ms, waiting.deadline_at_ms),
        (1_500, 2_500)
    );
    assert_eq!(
        (waiting.observed_at_ms, waiting.disposition),
        (2_000, Armed)
    );

    let armed = state(Budget, Armed);
    assert_eq!(
        state_after_resolution(armed, ApprovalResolution::Approved),
        armed
    );
    for (resolution, cause) in [
        (ApprovalResolution::Denied, TurnTimeoutCause::ApprovalDenied),
        (
            ApprovalResolution::Expired,
            TurnTimeoutCause::ApprovalExpired,
        ),
        (
            ApprovalResolution::Disconnected,
            TurnTimeoutCause::ApprovalDisconnected,
        ),
    ] {
        let next = state_after_resolution(dormant, resolution);
        let expected = TimeoutState {
            cause,
            deadline_at_ms: 2_000,
            disposition: Armed,
            ..dormant
        };
        assert_eq!(next, expected);
    }

    let exact = window(Some(1_000), Some(3_000));
    assert!(approval_window_matches(armed, exact));
    assert!(!approval_window_matches(armed, none));
    assert!(!approval_window_matches(dormant, exact));
    assert!(!approval_window_matches(
        armed,
        window(Some(1_001), Some(3_000))
    ));
    assert!(!approval_window_matches(
        armed,
        window(Some(1_000), Some(3_001))
    ));
    assert!(!approval_window_matches(
        state(ServiceDeadline, Armed),
        exact
    ));
    assert!(approval_window_matches(state(ApprovalDenied, Armed), none));
    let service = state(ServiceDeadline, Armed);
    assert!(timeout_state_valid(service, 1, true, None));
    assert!(timeout_state_valid(armed, 1, true, Some(exact)));
    for invalid in [
        timeout_state_valid(service, 2, true, None),
        timeout_state_valid(service, 1, false, None),
        timeout_state_valid(armed, 1, true, None),
        timeout_state_valid(state(ServiceDeadline, Dormant), 1, true, None),
        // Committed at 3,000 but observed at 2,000.
        timeout_state_valid(state(ServiceDeadline, TERMINAL), 1, true, None),
    ] {
        assert!(!invalid);
    }
    assert!(timeout_state_valid(expired, 1, true, None));
    for (revision, valid) in [
        (0, false),
        (1, true),
        (9_007_199_254_740_991, true),
        (9_007_199_254_740_992, false),
    ] {
        let state = TimeoutState {
            revision,
            ..service
        };
        assert_eq!(timeout_state_valid(state, 1, true, None), valid);
    }
    for (since, deadline, observed, valid) in [
        (0, 0, 0, true),
        (-1, 0, 0, false),
        (1, 0, 1, false),
        (1, 1, 0, false),
    ] {
        let state = TimeoutState {
            waiting_since_ms: since,
            deadline_at_ms: deadline,
            observed_at_ms: observed,
            ..service
        };
        assert_eq!(timeout_state_valid(state, 1, true, None), valid);
    }
}

#[test]
fn admission_starts_at_revision_one_with_the_given_times() {
    let service = TurnTimeout::admit_timeout(
        binding(),
        ACTION.into(),
        TurnTimeoutCause::ServiceDeadline,
        1_000,
        3_000,
    );
    let service = serde_json::to_value(service.unwrap()).unwrap();
    assert_eq!(service["version"], 1);
    assert_eq!(service["revision"], 1);
    assert_eq!(service["cause"], "service_deadline");
    assert_eq!(service["waiting_since_ms"], 1_000);
    assert_eq!(service["observed_at_ms"], 1_000);
    assert_eq!(service["deadline_at_ms"], 3_000);
    assert_eq!(service["disposition"], json!({"state": "armed"}));
    let approval = TurnTimeout::admit_approval(
        binding(),
        ACTION.into(),
        ApprovalLimits::default(),
        clock(0, 0),
        1_000,
    );
    let approval = serde_json::to_value(approval.unwrap()).unwrap();
    assert_eq!(approval["revision"], 1);
    assert_eq!(approval["cause"], "approval_budget");
    for time in ["waiting_since_ms", "observed_at_ms", "deadline_at_ms"] {
        assert_eq!(approval[time], 1_000);
    }
    assert_eq!(approval["disposition"], json!({"state": "dormant"}));
    assert_eq!(
        approval["approval"]["limits"],
        json!({"episode_ms": 300_000, "total_ms": 300_000})
    );
}

#[test]
fn each_cause_keeps_its_public_failure() {
    for (cause, class, detail) in [
        (
            TurnTimeoutCause::ServiceDeadline,
            "agent_turn_timeout",
            "The server ended this turn because its time limit was reached. Earlier work may have completed. Review the conversation before sending a new message; this turn will not be replayed automatically.",
        ),
        (
            TurnTimeoutCause::ApprovalBudget,
            "approval_timeout",
            "The turn ended because its confirmed approval wait exceeded the allowed time. Earlier work may have completed. Execution cleanup is still required before continuing.",
        ),
        (
            TurnTimeoutCause::ApprovalDenied,
            "approval_denied",
            "The required approval was denied. This turn has ended and will not be replayed automatically.",
        ),
        (
            TurnTimeoutCause::ApprovalExpired,
            "approval_expired",
            "The required approval expired. This turn has ended and will not be replayed automatically.",
        ),
        (
            TurnTimeoutCause::ApprovalDisconnected,
            "approval_wait_disconnected",
            "The approval wait ended without a resumable operation. This turn has ended and will not be replayed automatically.",
        ),
    ] {
        let failure = cause.failure();
        assert_eq!((&*failure.class, &*failure.detail), (class, detail));
    }
}

#[test]
fn binding_and_active_turn_compare_every_field() {
    binding().validate().unwrap();
    type Change = fn(&mut TurnTimeoutBinding);
    let changes: [Change; 14] = [
        |b| b.agent_id.0.clear(),
        |b| b.creation_key = "k".repeat(257),
        |b| b.creation_fingerprint.truncate(63),
        |b| b.creation_fingerprint = "g".repeat(64),
        |b| b.command_id.0 = "cmd\n".into(),
        |b| b.turn_sequence = 0,
        |b| b.operation_sequence = 0,
        |b| b.runtime_generation = 0,
        |b| b.runtime_boot.push('B'),
        |b| b.conversation_id.push('x'),
        |b| b.turn_sequence = 10,
        |b| b.runtime_generation = 5,
        |b| b.prompt_id.truncate(77),
        |b| {
            b.conversation_id = "c".repeat(1_025);
            b.prompt_id = PromptIdentity::new(&b.conversation_id, 4, 9)
                .as_str()
                .into();
        },
    ];
    for change in changes {
        let mut changed = binding();
        change(&mut changed);
        assert_eq!(changed.validate(), Err(TurnTimeoutError::Invalid));
    }
    let mut longest = binding();
    longest.conversation_id = "c".repeat(1_024);
    longest.prompt_id = PromptIdentity::new(&longest.conversation_id, 4, 9)
        .as_str()
        .into();
    longest.validate().unwrap();

    let bound = AgentIncarnation {
        agent_id: "agent",
        creation_key: "key",
        creation_fingerprint: "print",
    };
    let turn = TimeoutTurn {
        turn_sequence: 3,
        runtime_generation: 2,
        conversation_id: "conversation",
    };
    let working = ObservedTurn {
        active_turn: Some(3),
        runtime_generation: Some(2),
        conversation_id: Some("conversation"),
        status: AgentStatus::Working,
        stop_requested: false,
    };
    let waiting = ObservedTurn {
        status: AgentStatus::WaitingApproval,
        ..working
    };
    assert!(same_incarnation(bound, bound));
    assert!(active_timeout_turn(bound, turn, bound, working));
    assert!(active_timeout_turn(bound, turn, bound, waiting));
    for other in [
        AgentIncarnation {
            agent_id: "other",
            ..bound
        },
        AgentIncarnation {
            creation_key: "other",
            ..bound
        },
        AgentIncarnation {
            creation_fingerprint: "other",
            ..bound
        },
    ] {
        assert!(!same_incarnation(bound, other));
        assert!(!active_timeout_turn(bound, turn, other, working));
    }
    for observed in [
        ObservedTurn {
            active_turn: Some(4),
            ..working
        },
        ObservedTurn {
            active_turn: None,
            ..working
        },
        ObservedTurn {
            runtime_generation: Some(1),
            ..working
        },
        ObservedTurn {
            runtime_generation: None,
            ..working
        },
        ObservedTurn {
            conversation_id: Some("other"),
            ..working
        },
        ObservedTurn {
            conversation_id: None,
            ..working
        },
        ObservedTurn {
            stop_requested: true,
            ..working
        },
        ObservedTurn {
            status: AgentStatus::Ready,
            ..working
        },
    ] {
        assert!(!active_timeout_turn(bound, turn, bound, observed));
    }
}

#[test]
fn receipts_bind_shorten_and_end_one_wait() {
    let clock = budget_clock();
    let known = [
        operation("op-1", None, None),
        operation("op-2", Some(500), None),
    ];
    assert_eq!(bound_operation(&known, &operation_binding("op-2")), Ok(1));
    for change in 0..4 {
        let mut other = operation_binding("op-2");
        match change {
            0 => other.operation_id.push('x'),
            1 => other.model_attempt_id.push('x'),
            2 => other.provider.push('x'),
            _ => other.authority_digest = "e".repeat(64),
        }
        assert_eq!(
            bound_operation(&known, &other),
            Err(TurnTimeoutError::Conflict)
        );
        let step = registration(&known, &other, clock, None, 5_000);
        let expected = if change == 0 {
            Registration::Append {
                registered_at_ms: 5_000,
            }
        } else {
            Registration::Refuse
        };
        assert_eq!(step, expected);
    }
    let old = operation_binding("op-1");
    let new = operation_binding("op-3");
    let step = |deadline, now| registration(&known, &new, clock, deadline, now);
    // A replay stays allowed after the clock and the deadline.
    assert_eq!(
        registration(&known, &old, clock, Some(1), 9_001),
        Registration::Replay
    );
    assert_eq!(step(Some(5_000), 1), Registration::Refuse);
    assert_eq!(
        step(Some(5_001), 1),
        Registration::Append {
            registered_at_ms: 5_000
        }
    );
    assert_eq!(
        step(None, 9_000),
        Registration::Append {
            registered_at_ms: 9_000
        }
    );
    assert_eq!(step(None, 9_001), Registration::Refuse);
    let many: Vec<_> = (0..64)
        .map(|index| operation(&format!("many-{index}"), None, None))
        .collect();
    assert_eq!(
        registration(&many, &new, clock, None, 5_000),
        Registration::Refuse
    );
    assert!(matches!(
        registration(&many[..63], &new, clock, None, 5_000),
        Registration::Append { .. }
    ));

    assert_eq!(service_time(5, -7), Ok(-2));
    assert_eq!(service_time(i64::MAX, 1), Err(TurnTimeoutError::Invalid));
    assert_eq!((later(1, 2), later(2, 1)), (2, 2));

    let digest = "d".repeat(64);
    let fresh = "e".repeat(64);
    let receipt = |revision, created_at_ms, expires_at_ms| PendingReceipt {
        revision,
        review_id: "review",
        created_at_ms,
        expires_at_ms,
        sha256: &fresh,
    };
    let record = |started_at_ms, expires_at_ms| {
        Ok(PendingEffect::Record {
            observed_at_ms: 5_000,
            started_at_ms,
            expires_at_ms,
        })
    };
    let conflict = Err(TurnTimeoutError::Conflict);
    let new = operation("op-1", None, None);
    let open = operation("op-2", Some(500), None);
    let effect = |operation, receipt| pending_effect(operation, receipt, clock, 4_000);
    assert_eq!(effect(&new, receipt(1, 1_000, 2_000)), record(990, 1_990));
    // The latest possible creation time still reaches the registration.
    assert_eq!(effect(&new, receipt(1, 80, 2_000)), record(100, 1_990));
    assert_eq!(effect(&new, receipt(1, 79, 2_000)), conflict);
    assert_eq!(effect(&new, receipt(1, 90, 110)), record(100, 100));
    assert_eq!(effect(&new, receipt(1, 90, 109)), conflict);
    assert_eq!(effect(&new, receipt(1, 5_010, 6_000)), record(5_000, 5_990));
    assert_eq!(effect(&new, receipt(1, 5_011, 6_000)), conflict);
    assert_eq!(effect(&new, receipt(1, 1_000, 999)), conflict);
    assert_eq!(
        effect(&new, receipt(1, i64::MAX, i64::MAX)),
        Err(TurnTimeoutError::Invalid)
    );
    // A later receipt can shorten the wait but never restarts or extends it.
    assert_eq!(effect(&open, receipt(2, 1_000, 7_000)), record(500, 6_990));
    assert_eq!(effect(&open, receipt(2, 300, 8_500)), record(290, 8_000));
    assert_eq!(effect(&open, receipt(1, 1_000, 7_000)), conflict);
    let repeated = PendingReceipt {
        sha256: &digest,
        ..receipt(1, 1_000, 7_000)
    };
    assert_eq!(effect(&open, repeated), Ok(PendingEffect::Replay));
    let closed = operation("op-2", Some(500), Some(600));
    assert_eq!(effect(&closed, receipt(2, 1_000, 7_000)), conflict);
    assert_eq!(
        pending_effect(&new, receipt(1, 1_000, 2_000), clock, 9_001),
        conflict
    );
    let unnamed = PendingReceipt {
        review_id: "",
        ..receipt(1, 1_000, 2_000)
    };
    assert_eq!(effect(&new, unnamed), conflict);

    let receipt = |revision, resolved_at_ms, resolution| ResolutionReceipt {
        revision,
        resolved_at_ms,
        resolution,
        sha256: &fresh,
    };
    let record = |observed_at_ms, ended_at_ms| {
        Ok(ResolutionEffect::Record {
            observed_at_ms,
            ended_at_ms,
        })
    };
    let conflict = Err(TurnTimeoutError::Conflict);
    let (yes, no) = (ApprovalResolution::Approved, ApprovalResolution::Denied);
    let effect = |receipt, now| resolution_effect(&open, receipt, clock, now);
    assert_eq!(effect(receipt(2, 1_000, yes), 1), record(5_000, 1_020));
    assert_eq!(effect(receipt(2, 4_990, yes), 1), record(5_000, 5_000));
    assert_eq!(effect(receipt(2, 5_010, yes), 1), record(5_000, 5_000));
    assert_eq!(effect(receipt(2, 5_011, yes), 1), conflict);
    assert_eq!(effect(receipt(2, 480, yes), 1), record(5_000, 500));
    assert_eq!(effect(receipt(2, 479, yes), 1), conflict);
    assert_eq!(effect(receipt(2, 7_980, yes), 8_500), record(8_500, 8_000));
    assert_eq!(effect(receipt(2, 7_981, yes), 8_500), conflict);
    assert_eq!(effect(receipt(2, 7_981, no), 8_500), record(8_500, 8_001));
    assert_eq!(effect(receipt(2, 1_000, yes), 9_001), conflict);
    assert_eq!(effect(receipt(1, 1_000, yes), 1), conflict);
    assert_eq!(
        effect(receipt(2, i64::MIN, no), 1),
        Err(TurnTimeoutError::Invalid)
    );
    let repeated = ResolutionReceipt {
        sha256: &digest,
        ..receipt(1, 1_000, yes)
    };
    assert_eq!(effect(repeated, 1), Ok(ResolutionEffect::Replay));
    assert_eq!(
        resolution_effect(&new, receipt(2, 1_000, yes), clock, 1),
        conflict
    );
    assert_eq!(
        resolution_effect(&closed, receipt(2, 1_000, yes), clock, 1),
        conflict
    );
}

#[test]
fn waits_are_counted_once_and_set_the_earliest_deadline() {
    // 1,000 to 1,400 and 1,200 to 1,700 overlap; the third wait starts at 3,000.
    let mut operations = vec![
        operation("op-1", Some(1_000), Some(1_400)),
        operation("op-2", Some(1_200), Some(1_700)),
        operation("op-3", Some(3_000), None),
        operation("op-4", None, None),
    ];
    assert_eq!(next_wait(&operations, i64::MIN), Some((1_000, 1_400)));
    assert_eq!(next_wait(&operations, 1_400), Some((1_400, 1_700)));
    assert_eq!(next_wait(&operations, 1_700), Some((3_000, i64::MAX)));
    assert_eq!(next_wait(&operations[..2], 1_700), None);
    for (now, consumed) in [
        (999, 0),
        (1_001, 1),
        (1_300, 300),
        (1_700, 700),
        (2_999, 700),
        (3_001, 701),
    ] {
        assert_eq!(consumed_wait_ms(&operations, 0, now), consumed);
        assert_eq!(consumed_wait_ms(&operations, now, 0), consumed);
    }
    let whole = operation("op-5", Some(i64::MIN), None);
    assert_eq!(consumed_wait_ms(&[whole], 0, i64::MAX), i64::MAX);

    for (start, expiry, episode, end) in [
        (1_000, None, 700, 1_700),
        (1_000, Some(1_699), 700, 1_699),
        (1_000, Some(1_701), 700, 1_700),
        (i64::MAX, None, 1, i64::MAX),
        (i64::MIN, None, -1, i64::MIN),
    ] {
        assert_eq!(episode_end_ms(start, expiry, episode), end);
    }

    let budget = |episode, total, operations: &[ApprovalOperation]| -> ApprovalBudget {
        serde_json::from_value(json!({
            "limits": {"episode_ms": episode, "total_ms": total},
            "clock": {"offset_min_ms": 0, "offset_max_ms": 0, "valid_until_ms": 900_000},
            "admitted_at_ms": 100,
            "observed_at_ms": 5_000,
            "operations": serde_json::to_value(operations).unwrap(),
        }))
        .unwrap()
    };
    // 700 ms are used before the open wait, so 1,500 ms last until 3,800.
    let current = budget(1_000, 1_500, &operations);
    current.validate().unwrap();
    assert!(current.is_waiting());
    assert_eq!(current.waiting_since_ms(), Some(3_000));
    assert_eq!(current.deadline_at_ms(), Some(3_800));
    assert_eq!(current.consumed_ms(0), 2_700);
    assert_eq!(
        budget(500, 1_500, &operations).deadline_at_ms(),
        Some(3_500)
    );
    assert_eq!(
        budget(1_000, 700, &operations).deadline_at_ms(),
        Some(1_700)
    );
    assert_eq!(
        budget(1_000, 701, &operations).deadline_at_ms(),
        Some(3_001)
    );
    // An approval after the end of its own episode does not undo that end.
    assert_eq!(
        budget(399, 1_500, &operations[..2]).deadline_at_ms(),
        Some(1_399)
    );
    assert_eq!(budget(500, 1_500, &operations[..2]).deadline_at_ms(), None);
    operations.truncate(2);
    let ended = budget(500, 1_500, &operations);
    assert!(!ended.is_waiting());
    assert_eq!(ended.waiting_since_ms(), None);
    assert_eq!(ended.consumed_ms(0), 700);
}

#[test]
fn retained_operations_need_one_complete_ordered_receipt() {
    let clock = budget_clock();
    let unsent = operation("op-1", None, None);
    let open = operation("op-1", Some(500), None);
    let ended = operation("op-1", Some(500), Some(5_000));
    for valid in [&unsent, &open, &ended] {
        assert!(approval_operation_valid(valid, clock));
    }
    type Change = fn(&mut ApprovalOperation);
    let refused = |base: &ApprovalOperation, changes: &[Change]| {
        for (index, change) in changes.iter().enumerate() {
            let mut changed = base.clone();
            change(&mut changed);
            assert!(!approval_operation_valid(&changed, clock), "change {index}");
        }
    };
    refused(
        &unsent,
        &[
            |o| o.registered_at_ms = 99,
            |o| o.registered_at_ms = 5_001,
            |o| o.revision = 1,
            |o| o.review_id = Some("review".into()),
            |o| o.ended_at_ms = Some(600),
            |o| o.resolution = Some(ApprovalResolution::Denied),
            |o| o.binding.provider = "p".repeat(65),
        ],
    );
    refused(
        &open,
        &[
            |o| o.revision = 0,
            |o| o.revision = 9_007_199_254_740_992,
            |o| o.receipt_sha256 = None,
            |o| o.receipt_sha256 = Some("d".repeat(63)),
            |o| o.review_id = Some("r".repeat(257)),
            |o| o.expires_at_ms = None,
            |o| o.expires_at_ms = Some(499),
            |o| o.started_at_ms = Some(99),
            |o| o.started_at_ms = Some(5_001),
            |o| o.ended_at_ms = Some(600),
            |o| o.resolution = Some(ApprovalResolution::Denied),
        ],
    );
    refused(
        &ended,
        &[
            |o| o.ended_at_ms = Some(499),
            |o| o.ended_at_ms = Some(5_001),
            |o| o.expires_at_ms = Some(4_999),
        ],
    );
    let mut denied = ended.clone();
    denied.expires_at_ms = Some(4_999);
    denied.resolution = Some(ApprovalResolution::Denied);
    assert!(approval_operation_valid(&denied, clock));
    let mut last = open.clone();
    last.revision = 9_007_199_254_740_991;
    last.expires_at_ms = Some(500);
    assert!(approval_operation_valid(&last, clock));

    let two = [open.clone(), operation("op-2", None, None)];
    assert!(approval_budget_valid(clock, &two));
    assert!(!approval_budget_valid(clock, &[open.clone(), open]));
    let many: Vec<_> = (0..65)
        .map(|index| operation(&format!("many-{index}"), None, None))
        .collect();
    assert!(approval_budget_valid(clock, &many[..64]));
    assert!(!approval_budget_valid(clock, &many));
    for (episode, total, low, high, until, valid) in [
        (300_000, 300_000, 0, 4_000, 100, true),
        (0, 1, 0, 0, 100, false),
        (300_001, 1, 0, 0, 100, false),
        (1, 0, 0, 0, 100, false),
        (1, 300_001, 0, 0, 100, false),
        (1, 1, 1, 0, 100, false),
        (1, 1, 0, 4_001, 100, false),
        (1, 1, i64::MIN, i64::MAX, 100, false),
        (1, 1, 0, 0, 99, false),
    ] {
        let clock = BudgetClock {
            episode_ms: episode,
            total_ms: total,
            offset_min_ms: low,
            offset_max_ms: high,
            valid_until_ms: until,
            ..clock
        };
        assert_eq!(approval_budget_valid(clock, &[]), valid);
    }
    for (admitted_at_ms, observed_at_ms) in [(-1, 0), (101, 100)] {
        let clock = BudgetClock {
            admitted_at_ms,
            observed_at_ms,
            ..clock
        };
        assert!(!approval_budget_valid(clock, &[]));
    }
}

fn waiting_timeout() -> (TurnTimeout, TurnTimeout) {
    let admitted = TurnTimeout::admit_approval(
        binding(),
        ACTION.into(),
        limits(60_000, 100_000),
        clock(0, 0),
        1_000,
    )
    .unwrap();
    let registered = admitted
        .register_approval_operation(1, operation_binding("op-1"), 1_000)
        .unwrap()
        .register_approval_operation(2, operation_binding("op-2"), 1_000)
        .unwrap();
    let waiting = registered
        .observe_pending_approval(3, &pending("op-1", 3, 2_000, 90_000), 3_000)
        .unwrap();
    (registered, waiting)
}

#[test]
fn events_follow_the_first_outcome_of_each_wait() {
    use ApprovalResolution as Answer;
    use ExternalApprovalResolution as Public;
    use TimeoutDisposition::{Armed, Dormant, Superseded};
    let causes = [
        (TurnTimeoutCause::ServiceDeadline, Public::TimedOut),
        (TurnTimeoutCause::ApprovalBudget, Public::TimedOut),
        (TurnTimeoutCause::ApprovalDenied, Public::Cancelled),
        (TurnTimeoutCause::ApprovalExpired, Public::Cancelled),
        (TurnTimeoutCause::ApprovalDisconnected, Public::Cancelled),
    ];
    for (cause, ended) in causes {
        for (disposition, expected) in [
            (Dormant, None),
            (Armed, None),
            (Superseded, Some(Public::Cancelled)),
            (TERMINAL, Some(ended)),
        ] {
            assert_eq!(wait_outcome(None, disposition, cause), expected);
            for (answer, public) in [
                (Answer::Approved, Public::Approved),
                (Answer::Denied, Public::Denied),
                (Answer::Expired, Public::Expired),
                (Answer::Disconnected, Public::Disconnected),
            ] {
                assert_eq!(wait_outcome(Some(answer), disposition, cause), Some(public));
            }
        }
    }
    let outcomes = [
        None,
        Some(Public::Approved),
        Some(Public::Denied),
        Some(Public::Expired),
        Some(Public::Disconnected),
        Some(Public::TimedOut),
        Some(Public::Cancelled),
    ];
    for left in outcomes {
        for right in outcomes {
            assert_eq!(same_outcome(left, right), left == right);
        }
    }

    let view = ApprovalView {
        id: "external_1".into(),
        provider: "external".into(),
        wait: ObservedWait {
            start_ms: 1,
            deadline_ms: 2,
            resolution: None,
        },
    };
    let mut others = vec![view.clone(); 5];
    others[0].id.push('x');
    others[1].provider.push('x');
    others[2].wait.start_ms = 2;
    others[3].wait.deadline_ms = 1;
    others[4].wait.resolution = Some(Public::Denied);
    assert!(!already_published(&others, &view));
    others.push(view.clone());
    assert!(already_published(&others, &view));

    for (turn, action, same, now, before, follows) in [
        (true, true, true, 4, 4, true),
        (true, true, false, 4, 4, false),
        (true, true, false, 5, 4, true),
        (true, true, false, 3, 4, false),
        (false, true, true, 4, 4, false),
        (true, false, true, 4, 4, false),
    ] {
        assert_eq!(history_follows(turn, action, same, now, before), follows);
    }

    let (registered, waiting) = waiting_timeout();
    assert!(!registered.is_waiting_for_external_approval());
    assert!(waiting.is_waiting_for_external_approval());
    let events = waiting.approval_events_since(&registered).unwrap();
    assert!(matches!(
        &events[..],
        [AgentLogKind::ExternalApprovalRequested { provider, turn_sequence: 9, revision: 4, waiting_since, deadline_at, .. }]
            if provider == "external"
                && waiting_since == "1970-01-01T00:00:02.000Z"
                && deadline_at == "1970-01-01T00:01:02.000Z"
    ));
    assert_eq!(waiting.approval_events_since(&waiting), Ok(vec![]));
    assert_eq!(
        registered.approval_events_since(&waiting),
        Err(TurnTimeoutError::Conflict)
    );
    let denied = waiting
        .observe_approval_resolution(4, &resolved("op-1", 4, 5_000, Answer::Denied), 6_000)
        .unwrap();
    for since in [&registered, &waiting] {
        let events = denied.approval_events_since(since).unwrap();
        assert!(matches!(
            &events[..],
            [AgentLogKind::ExternalApprovalResolved {
                turn_sequence: 9,
                resolution: Public::Denied,
                ..
            }]
        ));
    }
    // The provider's answer stays the outcome after the turn itself has ended.
    let ended = denied.expire(denied.revision(), 6_000).unwrap();
    assert_eq!(ended.cause(), TurnTimeoutCause::ApprovalDenied);
    assert_eq!(ended.approval_events_since(&denied), Ok(vec![]));
}

fn stored_operation(timeout: &TurnTimeout) -> Value {
    serde_json::to_value(timeout).unwrap()["approval"]["operations"][0].clone()
}

#[test]
fn receipt_and_public_ids_match_literal_digests() {
    let (registered, waiting) = waiting_timeout();
    assert_eq!(
        stored_operation(&waiting)["receipt_sha256"],
        "13e72f93155862214cfdbd96d2fa747bd3703ce2d0ceaec55329bbf9c9365fd1"
    );
    let events = waiting.approval_events_since(&registered).unwrap();
    let [AgentLogKind::ExternalApprovalRequested { approval_id, .. }] = &events[..] else {
        panic!("one wait must be published")
    };
    assert_eq!(
        approval_id,
        "external_017eb14027485e0ad096a13c1b33c474877750b300c7c081bf747331ed0bbd8d"
    );
    let receipt = resolved("op-1", 4, 5_000, ApprovalResolution::Denied);
    let denied = waiting
        .observe_approval_resolution(4, &receipt, 6_000)
        .unwrap();
    assert_eq!(
        stored_operation(&denied)["receipt_sha256"],
        "067a58ec9823a93090a3987ffe4e50251695b30e8aa9d8457ffe2861499f45d1"
    );
    // Another field in the receipt is another receipt, not a replay.
    let mut other = pending("op-1", 3, 2_000, 90_000);
    other.review_id = "review-2".into();
    assert_eq!(
        waiting.observe_pending_approval(4, &other, 3_000),
        Err(TurnTimeoutError::Conflict)
    );
}

#[test]
fn public_wait_times_keep_canonical_milliseconds() {
    let published = |start: i64| {
        let created = PendingApprovalReceipt {
            expires_at_ms: start + 1,
            ..pending("op-1", 1, start, 0)
        };
        let clock = ApprovalClockBounds {
            valid_until_ms: i64::MAX,
            ..clock(0, 0)
        };
        let action = ACTION.to_string();
        let admitted =
            TurnTimeout::admit_approval(binding(), action, limits(1, 1), clock, start).unwrap();
        let registered = admitted
            .register_approval_operation(1, operation_binding("op-1"), start)
            .unwrap();
        let waiting = registered
            .observe_pending_approval(2, &created, start)
            .unwrap();
        waiting.approval_events_since(&registered)
    };
    for (ms, since, until) in [
        (0, "1970-01-01T00:00:00.000Z", "1970-01-01T00:00:00.001Z"),
        (
            1_009,
            "1970-01-01T00:00:01.009Z",
            "1970-01-01T00:00:01.010Z",
        ),
        (
            1_099,
            "1970-01-01T00:00:01.099Z",
            "1970-01-01T00:00:01.100Z",
        ),
        (
            951_782_399_999,
            "2000-02-28T23:59:59.999Z",
            "2000-02-29T00:00:00.000Z",
        ),
    ] {
        let events = published(ms).unwrap();
        assert!(matches!(
            &events[..],
            [AgentLogKind::ExternalApprovalRequested { waiting_since, deadline_at, .. }]
                if waiting_since == since && deadline_at == until
        ));
    }
    // Year 10000 does not fit the public form.
    assert_eq!(
        published(253_402_300_800_000),
        Err(TurnTimeoutError::Invalid)
    );
}

/// The derived codecs that stored these values before.
mod derived {
    use serde::{Deserialize, Serialize};

    #[derive(Debug, Serialize, Deserialize)]
    #[serde(rename_all = "snake_case")]
    pub enum TurnTimeoutCause {
        ServiceDeadline,
        ApprovalBudget,
        ApprovalDenied,
        ApprovalExpired,
        ApprovalDisconnected,
    }

    #[derive(Debug, Serialize, Deserialize)]
    #[serde(rename_all = "snake_case")]
    pub enum TimeoutEffectState {
        Unknown,
        Dispatched,
        NotSent,
    }

    #[derive(Debug, Serialize, Deserialize)]
    #[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
    pub enum TimeoutDisposition {
        Dormant,
        Armed,
        Terminal {
            committed_at_ms: i64,
            effect: TimeoutEffectState,
        },
        Superseded,
    }

    #[derive(Debug, Serialize, Deserialize)]
    #[serde(rename_all = "snake_case")]
    pub enum ApprovalResolution {
        Approved,
        Denied,
        Expired,
        Disconnected,
    }

    #[derive(Debug, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct ApprovalOperationBinding {
        pub operation_id: String,
        pub model_attempt_id: String,
        pub provider: String,
        pub authority_digest: String,
    }

    #[derive(Debug, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct Operation {
        pub binding: ApprovalOperationBinding,
        pub registered_at_ms: i64,
        pub revision: u64,
        pub receipt_sha256: Option<String>,
        pub review_id: Option<String>,
        pub started_at_ms: Option<i64>,
        pub expires_at_ms: Option<i64>,
        pub ended_at_ms: Option<i64>,
        pub resolution: Option<ApprovalResolution>,
    }
}

/// Reads one text with both codecs. They accept the same texts, give the same value, word every
/// refusal the same way and write the same text again. Says whether the text was accepted.
fn read_as_before<New, Old>(text: &str) -> bool
where
    New: serde::Serialize + serde::de::DeserializeOwned + std::fmt::Debug,
    Old: serde::Serialize + serde::de::DeserializeOwned + std::fmt::Debug,
{
    fn outcome<T: serde::Serialize + std::fmt::Debug>(
        read: serde_json::Result<T>,
    ) -> Result<(String, String), String> {
        // The stored operation was a private type with the name `Operation`.
        read.map(|value| {
            let fields = format!("{value:?}")
                .trim_start_matches("Approval")
                .to_owned();
            (fields, serde_json::to_string(&value).unwrap())
        })
        .map_err(|error| error.to_string())
    }
    let old = outcome(serde_json::from_str::<Old>(text));
    assert_eq!(outcome(serde_json::from_str::<New>(text)), old, "{text}");
    if let Ok(value) = serde_json::from_str::<Value>(text) {
        assert_eq!(
            outcome(serde_json::from_value::<New>(value.clone())),
            outcome(serde_json::from_value::<Old>(value)),
            "{text}"
        );
    }
    old.is_ok()
}

fn read_place_as_before<'de, New, Old>(place: u32) -> bool
where
    New: serde::Deserialize<'de> + std::fmt::Debug,
    Old: serde::Deserialize<'de> + std::fmt::Debug,
{
    use serde::de::{value::Error, IntoDeserializer};
    let read = || IntoDeserializer::<Error>::into_deserializer(place);
    let old = Old::deserialize(read()).map(|value| format!("{value:?}"));
    let new = New::deserialize(read()).map(|value| format!("{value:?}"));
    assert_eq!(new, old, "{place}");
    old.is_ok()
}

#[test]
fn stored_timeout_tags_are_unchanged() {
    use TimeoutDisposition::{Armed, Dormant, Superseded, Terminal};

    let tags = [
        "service_deadline",
        "approval_budget",
        "approval_denied",
        "approval_expired",
        "approval_disconnected",
        "unknown",
        "dispatched",
        "not_sent",
        "approved",
        "denied",
        "expired",
        "disconnected",
        "Approved",
        "NotSent",
        "",
    ];
    let mut accepted = [0; 3];
    for tag in tags {
        for text in [
            json!(tag).to_string(),
            json!({tag: null}).to_string(),
            json!({tag: 1}).to_string(),
            json!([tag]).to_string(),
        ] {
            accepted[0] +=
                usize::from(read_as_before::<TurnTimeoutCause, derived::TurnTimeoutCause>(&text));
            accepted[1] += usize::from(read_as_before::<
                TimeoutEffectState,
                derived::TimeoutEffectState,
            >(&text));
            accepted[2] += usize::from(read_as_before::<
                ApprovalResolution,
                derived::ApprovalResolution,
            >(&text));
        }
    }
    // Each tag counts as text and as a key without content.
    assert_eq!(accepted, [10, 6, 8]);
    let mut places = [0; 3];
    for place in 0..8 {
        places[0] += usize::from(read_place_as_before::<
            TurnTimeoutCause,
            derived::TurnTimeoutCause,
        >(place));
        places[1] += usize::from(read_place_as_before::<
            TimeoutEffectState,
            derived::TimeoutEffectState,
        >(place));
        places[2] += usize::from(read_place_as_before::<
            ApprovalResolution,
            derived::ApprovalResolution,
        >(place));
        assert_eq!(
            stored_cause(place).map(|cause| cause_form(cause).0),
            (place < 5).then_some(place)
        );
        assert_eq!(
            stored_effect(place).map(|effect| effect_form(effect).0),
            (place < 3).then_some(place)
        );
        assert_eq!(
            stored_resolution(place).map(|end| resolution_form(end).0),
            (place < 4).then_some(place)
        );
    }
    assert_eq!(places, [5, 3, 4]);

    let dispositions = [
        (r#"{"state":"dormant"}"#, true),
        (r#"{"state":"armed"}"#, true),
        (r#"{"state":"superseded"}"#, true),
        (
            r#"{"state":"terminal","committed_at_ms":-7,"effect":"not_sent"}"#,
            true,
        ),
        (
            r#"{"effect":"dispatched","committed_at_ms":9,"state":"terminal"}"#,
            true,
        ),
        (
            r#"{"state":"terminal","committed_at_ms":9223372036854775807,"effect":"unknown"}"#,
            true,
        ),
        (r#"{"state":"armed","committed_at_ms":1}"#, true),
        (r#"{"state":"terminal","committed_at_ms":1}"#, false),
        (r#"{"state":"terminal","effect":"unknown"}"#, false),
        (
            r#"{"state":"terminal","committed_at_ms":1.5,"effect":"unknown"}"#,
            false,
        ),
        (
            r#"{"state":"terminal","committed_at_ms":1,"effect":"sent"}"#,
            false,
        ),
        (
            r#"{"state":"terminal","committed_at_ms":1,"effect":"unknown","more":1}"#,
            false,
        ),
        (
            r#"{"state":"terminal","committed_at_ms":1,"committed_at_ms":2,"effect":"unknown"}"#,
            false,
        ),
        (r#"{"state":"Armed"}"#, false),
        (r#"{"state":2}"#, false),
        (r#"{"state":7}"#, false),
        (r#"{"state":null}"#, false),
        (r#"{}"#, false),
        (r#""armed""#, false),
        (r#"["armed"]"#, true),
        (r#"["terminal",5,"dispatched"]"#, true),
        (r#"["terminal",5]"#, false),
        (r#"null"#, false),
    ];
    for (text, expected) in dispositions {
        let read = read_as_before::<TimeoutDisposition, derived::TimeoutDisposition>(text);
        assert_eq!(read, expected, "{text}");
    }
    let ended = Some((4, TimeoutEffectState::Dispatched));
    let terminal = Terminal {
        committed_at_ms: 4,
        effect: TimeoutEffectState::Dispatched,
    };
    for (place, disposition, tag) in [
        (0, Dormant, "dormant"),
        (1, Armed, "armed"),
        (2, terminal, "terminal"),
        (3, Superseded, "superseded"),
    ] {
        let kept = if place == 2 { ended } else { None };
        assert_eq!(disposition_form(disposition), (tag, kept));
        assert_eq!(stored_disposition(place, kept), Some(disposition));
    }
    assert_eq!(stored_disposition(2, None), None);
    assert_eq!(stored_disposition(4, ended), None);
}

#[test]
fn stored_approval_operations_keep_every_field() {
    type Binding = ApprovalOperationBinding;
    let full = json!({
        "binding": {"operation_id": "op", "model_attempt_id": "attempt", "provider": "p", "authority_digest": "d"},
        "registered_at_ms": 1, "revision": 2, "receipt_sha256": "sha", "review_id": "review",
        "started_at_ms": 3, "expires_at_ms": 4, "ended_at_ms": 5, "resolution": "denied",
    });
    // Every field has its own value here, so a swapped field changes the stored text.
    let operation: ApprovalOperation = serde_json::from_value(full.clone()).unwrap();
    assert_eq!(serde_json::to_value(&operation).unwrap(), full);
    assert_eq!(operation.binding.operation_id, "op");
    assert_eq!(operation.binding.model_attempt_id, "attempt");
    assert_eq!(operation.binding.provider, "p");
    assert_eq!(operation.binding.authority_digest, "d");
    assert_eq!((operation.registered_at_ms, operation.revision), (1, 2));
    assert_eq!(operation.receipt_sha256.as_deref(), Some("sha"));
    assert_eq!(operation.review_id.as_deref(), Some("review"));
    assert_eq!(
        (operation.started_at_ms, operation.expires_at_ms),
        (Some(3), Some(4))
    );
    assert_eq!(operation.ended_at_ms, Some(5));
    assert_eq!(operation.resolution, Some(ApprovalResolution::Denied));

    let (mut accepted, mut refused) = (0, 0);
    let mut both = |record: &Value, nested: bool| {
        let text = record.to_string();
        let read = if nested {
            read_as_before::<Binding, derived::ApprovalOperationBinding>(&text)
        } else {
            read_as_before::<ApprovalOperation, derived::Operation>(&text)
        };
        *(if read { &mut accepted } else { &mut refused }) += 1;
    };
    for (record, nested) in [(&full, false), (&full["binding"], true)] {
        both(record, nested);
        let mut more = record.clone();
        more["more"] = json!(1);
        both(&more, nested);
        for name in record.as_object().unwrap().keys() {
            let mut missing = record.clone();
            missing.as_object_mut().unwrap().remove(name);
            both(&missing, nested);
            for value in [
                json!(null),
                json!(8),
                json!(-8),
                json!("other"),
                json!(true),
                json!([1]),
            ] {
                let mut changed = record.clone();
                changed[name] = value;
                both(&changed, nested);
            }
        }
        for other in [json!(null), json!([]), json!("op"), json!({})] {
            both(&other, nested);
        }
    }
    assert!(accepted > 20 && refused > 60, "{accepted} {refused}");
    let twice = r#"{"operation_id":"a","operation_id":"b","model_attempt_id":"","provider":"","authority_digest":""}"#;
    assert!(!read_as_before::<Binding, derived::ApprovalOperationBinding>(twice));
    let row = r#"["a","b","c","d"]"#;
    assert!(read_as_before::<Binding, derived::ApprovalOperationBinding>(row));
}

use cma_sandbox_domain::budget_error::BudgetError;
use cma_sandbox_domain::first_message::{
    FirstMessageDelivery::{self, *},
    FirstMessageFailure, FirstMessageRecord,
};
use cma_sandbox_domain::SandboxModelError;
use serde_json::json;

const AT: &str = "2026-01-02T03:04:05Z";
const LATER: &str = "2026-01-02T03:04:06Z";
const STATES: [FirstMessageDelivery; 7] = [
    Queued,
    DispatchFenced,
    WriteConfirmed,
    ExecutionObserved,
    Completed,
    Failed,
    RecoveryRequired,
];

fn failure() -> FirstMessageFailure {
    FirstMessageFailure::new("agent_turn_failed", "the turn failed", false, LATER).unwrap()
}

fn queued() -> FirstMessageRecord {
    FirstMessageRecord::new("creation-1", "hello", AT).unwrap()
}

fn in_state(state: FirstMessageDelivery) -> FirstMessageRecord {
    let mut record = queued();
    if state == Queued {
        return record;
    }
    record.fence_dispatch_for(2, 3, 4, AT.into()).unwrap();
    match state {
        WriteConfirmed => record.mark_write_confirmed(AT.into()),
        ExecutionObserved => record.mark_execution_observed(AT.into()),
        Completed => record.complete(AT.into()),
        Failed => record.fail(failure()),
        RecoveryRequired => record.require_recovery(failure()),
        _ => Ok(()),
    }
    .unwrap();
    assert_eq!(record.state, state);
    record
}

fn command_bound(mut record: FirstMessageRecord) -> FirstMessageRecord {
    let binding = json!({
        "schema_version": 1, "launch_id": "launch", "legacy_trigger_id": "trigger",
        "creation_key": "creation-1", "creation_fingerprint": "fingerprint",
        "agent_created_at": AT, "sandbox_created_at": AT, "profile_digest": "profile",
        "workspace_id": "workspace", "worktree_id": "worktree", "sandbox_id": "sandbox",
        "origin_key": "creation-1", "payload_sha256": "payload", "queued_at": AT,
        "receipt": {
            "envelope": {
                "schema_version": 1, "command_id": "command", "agent_id": "agent",
                "owner": {"kind": "person", "subject": "owner"},
                "actor": {"kind": "trigger", "subject": "owner", "launch_id": "launch"},
                "source": {"kind": "trigger", "reference": "launch"},
                "correlation_id": "key", "request_fingerprint": "request",
                "authorization": {"authority_id": "trigger-first:launch", "policy_revision": 1, "grant_revision": null},
                "command": {
                    "type": "message", "input": {"content": [{"type": "text", "text": "hello"}]},
                    "order": {"type": "append"}, "metadata": {}
                }
            },
            "response_id": null, "admitted_at": AT, "agent_order": 1, "event_cursor": 1
        },
        "key_sha256": "key", "queue_deadline": "2026-01-02T03:09:05Z"
    });
    record.common_binding = Some(serde_json::from_value(binding).unwrap());
    record
}

/// A refused step names its field and leaves the record as it was.
fn refused(
    record: &FirstMessageRecord,
    field: &'static str,
    step: impl Fn(&mut FirstMessageRecord) -> Result<(), SandboxModelError>,
) {
    let mut next = record.clone();
    assert_eq!(
        step(&mut next),
        Err(SandboxModelError::invalid_value(field))
    );
    assert_eq!(&next, record, "{field}");
}

#[test]
fn a_queued_message_is_dispatched_once_for_its_turn() {
    const FENCE: &str = "agent.conversation.first_message.dispatch_fence";
    let mut first = queued();
    first.fence_dispatch(2, 3, AT.into()).unwrap();
    assert_eq!((first.state, first.attempt), (DispatchFenced, 1));
    assert_eq!((first.fence_sequence, first.dispatch_generation), (3, 3));
    assert_eq!(first.turn_sequence, Some(2));

    for state in STATES.into_iter().filter(|state| *state != Queued) {
        refused(&in_state(state), FENCE, |r| {
            r.fence_dispatch(2, 3, AT.into())
        });
    }
    for (turn, fence, generation) in [(0, 3, 4), (2, 0, 4), (2, 3, 0)] {
        refused(&queued(), FENCE, |r| {
            r.fence_dispatch_for(turn, fence, generation, AT.into())
        });
    }

    let mut again = first.clone();
    again.retry_after_pre_write_failure().unwrap();
    refused(&again, FENCE, |r| r.fence_dispatch(5, 6, AT.into()));
    refused(&command_bound(again.clone()), FENCE, |r| {
        r.fence_dispatch(2, 6, AT.into())
    });
    again.fence_dispatch(2, 6, LATER.into()).unwrap();
    assert_eq!((again.attempt, again.fence_sequence), (2, 6));

    let mut last = queued();
    last.attempt = u32::MAX;
    refused(&last, "first_message.attempt", |r| {
        r.fence_dispatch(2, 3, AT.into())
    });
    let mut bound = command_bound(queued());
    bound.fence_dispatch(2, 3, AT.into()).unwrap();
    assert_eq!(bound.attempt, 1);
}

#[test]
fn each_step_accepts_only_its_states() {
    type Step = fn(&mut FirstMessageRecord) -> Result<(), SandboxModelError>;
    const STATE: &str = "agent.conversation.first_message.state";
    let steps: [(
        Step,
        bool,
        FirstMessageDelivery,
        &[FirstMessageDelivery],
        &str,
    ); 8] = [
        (
            |r| r.mark_write_confirmed(LATER.into()),
            false,
            WriteConfirmed,
            &[DispatchFenced],
            STATE,
        ),
        (
            |r| r.mark_write_confirmed(LATER.into()),
            true,
            WriteConfirmed,
            &[DispatchFenced, RecoveryRequired],
            STATE,
        ),
        (
            |r| r.mark_execution_observed(LATER.into()),
            false,
            ExecutionObserved,
            &[DispatchFenced, WriteConfirmed, RecoveryRequired],
            "agent.conversation.first_message.execution",
        ),
        (
            |r| r.complete(LATER.into()),
            false,
            Completed,
            &[
                DispatchFenced,
                WriteConfirmed,
                ExecutionObserved,
                RecoveryRequired,
            ],
            "agent.conversation.first_message.completion",
        ),
        (
            |r| r.fail(failure()),
            false,
            Failed,
            &[
                DispatchFenced,
                WriteConfirmed,
                ExecutionObserved,
                RecoveryRequired,
            ],
            "agent.conversation.first_message.failure",
        ),
        (
            |r| r.require_recovery(failure()),
            false,
            RecoveryRequired,
            &[DispatchFenced, WriteConfirmed],
            "agent.conversation.first_message.recovery",
        ),
        (
            |r| r.retry_after_pre_write_failure(),
            false,
            Queued,
            &[DispatchFenced],
            STATE,
        ),
        (
            |r| r.retry_after_pre_write_failure(),
            true,
            Queued,
            &[],
            "first_message.common_retry",
        ),
    ];
    for (number, (step, bound, target, accepted, field)) in steps.into_iter().enumerate() {
        for state in STATES {
            let record = match bound {
                true => command_bound(in_state(state)),
                false => in_state(state),
            };
            if !accepted.contains(&state) {
                refused(&record, field, step);
                continue;
            }
            let mut next = record.clone();
            step(&mut next).unwrap();
            assert_eq!(next.state, target, "step {number} from {state:?}");
            let failed = matches!(target, Failed | RecoveryRequired);
            assert_eq!(next.failure, failed.then(failure));
            assert_eq!(next.failed_at.as_deref(), failed.then_some(LATER));
            let written = match target {
                WriteConfirmed => &next.write_confirmed_at,
                ExecutionObserved => &next.execution_observed_at,
                Completed => &next.completed_at,
                Queued => {
                    assert_eq!(
                        (&next.dispatch_fenced_at, next.dispatch_generation),
                        (&None, 0)
                    );
                    continue;
                }
                _ => &next.failed_at,
            };
            assert_eq!(written.as_deref(), Some(LATER));
        }
    }
}

#[test]
fn recovery_needs_the_exact_payload_and_an_accepted_duplicate() {
    const FIELD: &str = "agent.conversation.first_message.recovery_authorization";
    let record = in_state(RecoveryRequired);
    let payload = record.payload_sha256.clone();
    let approve = |r: &mut FirstMessageRecord| r.authorize_recovery(&payload, true, LATER.into());

    let mut next = record.clone();
    approve(&mut next).unwrap();
    assert_eq!((next.state, next.recovery_generation), (Queued, 1));
    assert_eq!((next.attempt, next.queued_at.as_str()), (1, LATER));
    assert_eq!((next.turn_sequence, next.dispatch_generation), (None, 0));
    assert_eq!(
        (&next.failure, &next.failed_at, &next.dispatch_fenced_at),
        (&None, &None, &None)
    );

    refused(&record, FIELD, |r| {
        r.authorize_recovery("other", true, LATER.into())
    });
    refused(&record, FIELD, |r| {
        r.authorize_recovery(&payload, false, LATER.into())
    });
    refused(&command_bound(record.clone()), FIELD, approve);
    for state in STATES
        .into_iter()
        .filter(|state| *state != RecoveryRequired)
    {
        refused(&in_state(state), FIELD, approve);
    }
    let mut last = record;
    last.recovery_generation = u32::MAX;
    refused(&last, "first_message.recovery_generation", approve);
}

#[test]
fn an_ended_message_keeps_its_result_after_a_runtime_loss() {
    for state in STATES {
        let record = in_state(state);
        let ended = matches!(state, Completed | Failed);
        assert_eq!(record.is_terminal(), ended, "{state:?}");
        let mut next = record.clone();
        next.fail_runtime_loss(LATER.into()).unwrap();
        if ended {
            assert_eq!(next, record);
        } else {
            assert_eq!(next.state, Failed);
            assert_eq!(next.failed_at.as_deref(), Some(LATER));
            let failure = next.failure.unwrap();
            assert_eq!(
                (failure.code.as_str(), failure.retryable),
                ("runtime_lost", false)
            );
        }
    }
}

#[test]
fn an_ended_command_fails_only_its_unattempted_message() {
    const FIELD: &str = "first_message.common_failure";
    let mut next = command_bound(queued());
    next.fail_common_before_dispatch(LATER.into()).unwrap();
    assert_eq!((next.state, next.attempt), (Failed, 0));
    assert_eq!(
        next.failure.unwrap().code,
        "trigger_command_refused_before_dispatch"
    );

    let step = |r: &mut FirstMessageRecord| r.fail_common_before_dispatch(LATER.into());
    refused(&queued(), FIELD, step);
    for state in STATES.into_iter().filter(|state| *state != Queued) {
        refused(&command_bound(in_state(state)), FIELD, step);
    }
    let mut attempted = in_state(DispatchFenced);
    attempted.retry_after_pre_write_failure().unwrap();
    refused(&command_bound(attempted), FIELD, step);
}

#[test]
fn a_limit_refusal_fails_only_a_message_that_was_never_attempted() {
    const FIELD: &str = "first_message.admission_refusal";
    let mut budget = queued();
    budget
        .refuse_budget(BudgetError::OwnerExhausted, LATER.into())
        .unwrap();
    assert_eq!(
        (budget.state, budget.failed_at.as_deref()),
        (Failed, Some(LATER))
    );
    assert_eq!(budget.failure.unwrap().code, "owner_budget_exhausted");
    let mut capacity = queued();
    capacity.refuse_session_capacity(LATER.into()).unwrap();
    assert_eq!(
        capacity.failure.unwrap().code,
        "session_capacity_unavailable"
    );

    for state in STATES.into_iter().filter(|state| *state != Queued) {
        refused(&in_state(state), FIELD, |r| {
            r.refuse_session_capacity(LATER.into())
        });
    }
    let mut attempted = in_state(DispatchFenced);
    attempted.retry_after_pre_write_failure().unwrap();
    refused(&attempted, FIELD, |r| {
        r.refuse_budget(BudgetError::OwnerExhausted, LATER.into())
    });
}

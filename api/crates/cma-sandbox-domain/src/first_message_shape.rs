//! Structural validation for persisted first-message delivery evidence.

use crate::SandboxModelError;
use cma_types::seconds_from_rfc3339;
use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("first_message_shape_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum FirstMessageDelivery {
    Queued,
    DispatchFenced,
    WriteConfirmed,
    ExecutionObserved,
    Completed,
    Failed,
    RecoveryRequired,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct FirstMessageFailureShape<'a> {
    pub code: &'a str,
    pub detail: &'a str,
    pub retryable: bool,
    pub occurred_at: &'a str,
}

// Rule — Match a retained failure's code, detail, retryability and exact recorded occurrence time.
#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures retained_first_message_failure_rule(left, right, equal)))]
pub fn same_first_message_failure(
    left: &FirstMessageFailureShape<'_>,
    right: &FirstMessageFailureShape<'_>,
) -> bool {
    left.code == right.code
        && left.detail == right.detail
        && left.retryable == right.retryable
        && left.occurred_at == right.occurred_at
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct FirstMessageShape<'a> {
    pub state: FirstMessageDelivery,
    pub attempt: u32,
    pub recovery_generation: u32,
    pub fence_sequence: u64,
    pub dispatch_generation: u64,
    pub turn_sequence: Option<u64>,
    pub dispatch_fenced_at: Option<&'a str>,
    pub write_confirmed_at: Option<&'a str>,
    pub execution_observed_at: Option<&'a str>,
    pub completed_at: Option<&'a str>,
    pub failed_at: Option<&'a str>,
    pub failure: Option<FirstMessageFailureShape<'a>>,
}

/// What the end of a conversation startup does to its first message.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FirstMessageStartupStep {
    Retain,
    Fail,
    Refuse,
}

// Rule — A message was never attempted when it has no dispatch, no fence, no turn and no recovery.
#[cfg_attr(verus_keep_ghost, verus_spec(unattempted => ensures first_message_unattempted_rule(record, unattempted)))]
pub fn first_message_unattempted(record: &FirstMessageShape<'_>) -> bool {
    record.attempt == 0
        && record.recovery_generation == 0
        && record.fence_sequence == 0
        && record.dispatch_generation == 0
        && record.turn_sequence.is_none()
        && record.dispatch_fenced_at.is_none()
        && record.write_confirmed_at.is_none()
        && record.execution_observed_at.is_none()
}

// Rule — A failed startup fails a queued message once and retains an earlier
// failure. A message that was attempted or has another state is refused.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures first_message_startup_rule(record, step)))]
pub fn first_message_startup_step(record: &FirstMessageShape<'_>) -> FirstMessageStartupStep {
    if !first_message_unattempted(record) {
        return FirstMessageStartupStep::Refuse;
    }
    match record.state {
        FirstMessageDelivery::Failed => FirstMessageStartupStep::Retain,
        FirstMessageDelivery::Queued => FirstMessageStartupStep::Fail,
        _ => FirstMessageStartupStep::Refuse,
    }
}

/// Require a newly queued message with no issued dispatch or terminal evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures initial_first_message_matches(record, result)))]
pub fn valid_initial_first_message(record: &FirstMessageShape<'_>) -> bool {
    matches!(record.state, FirstMessageDelivery::Queued)
        && valid_first_message_shape(record)
        && record.attempt == 0
        && record.recovery_generation == 0
        && record.fence_sequence == 0
        && record.turn_sequence.is_none()
}

// Rule — A persisted first-message state requires its own exact delivery
// evidence. A failure before dispatch must carry an admitted terminal reason.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures first_message_shape_matches(record, result)))]
pub fn valid_first_message_shape(record: &FirstMessageShape<'_>) -> bool {
    let no_dispatch = record.dispatch_generation == 0
        && record.dispatch_fenced_at.is_none()
        && record.write_confirmed_at.is_none()
        && record.execution_observed_at.is_none();
    let unattempted = no_dispatch
        && record.attempt == 0
        && record.recovery_generation == 0
        && record.fence_sequence == 0
        && record.turn_sequence.is_none();
    let fenced = record.attempt > 0
        && record.fence_sequence > 0
        && record.dispatch_generation > 0
        && record.dispatch_fenced_at.is_some()
        && matches!(record.turn_sequence, Some(turn) if turn > 0);
    let no_terminal =
        record.completed_at.is_none() && record.failed_at.is_none() && record.failure.is_none();
    let terminal_failure =
        record.failed_at.is_some() && record.completed_at.is_none() && record.failure.is_some();
    match record.state {
        FirstMessageDelivery::Queued => no_dispatch && no_terminal,
        FirstMessageDelivery::DispatchFenced => {
            fenced
                && record.write_confirmed_at.is_none()
                && record.execution_observed_at.is_none()
                && no_terminal
        }
        FirstMessageDelivery::WriteConfirmed => {
            fenced
                && record.write_confirmed_at.is_some()
                && record.execution_observed_at.is_none()
                && no_terminal
        }
        FirstMessageDelivery::ExecutionObserved => {
            fenced && record.execution_observed_at.is_some() && no_terminal
        }
        FirstMessageDelivery::Completed => {
            fenced && record.completed_at.is_some() && record.failure.is_none()
        }
        FirstMessageDelivery::Failed => {
            if !terminal_failure || fenced {
                return terminal_failure;
            }
            match record.failure {
                Some(failure) if !failure.retryable => {
                    (no_dispatch && failure.code == "runtime_lost")
                        || (unattempted
                            && (failure.code == "trigger_command_refused_before_dispatch"
                                || ((failure.code == "agent_startup_failed"
                                    || failure.code == "owner_budget_exhausted"
                                    || failure.code == "turn_budget_exhausted"
                                    || failure.code == "budget_unavailable"
                                    || failure.code == "platform_budget_exhausted"
                                    || failure.code == "session_capacity_unavailable")
                                    && matches!(record.failed_at, Some(at) if at == failure.occurred_at))))
                }
                _ => false,
            }
        }
        FirstMessageDelivery::RecoveryRequired => fenced && terminal_failure,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_FIRST_MESSAGE_BYTES: usize = 256 * 1024;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_FIRST_MESSAGE_ORIGIN_KEY_BYTES: usize = 256;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct FirstMessageRecordView<'a> {
    pub origin_key: &'a str,
    pub text: &'a str,
    pub payload_sha256: &'a str,
    pub queued_at: &'a str,
    pub delivery: FirstMessageShape<'a>,
}

// Rule — Stored first-message text has a UTF-8 size bound and a non-whitespace scalar.
#[allow(
    clippy::needless_as_bytes,
    reason = "Use Verus's byte-slice length specification"
)]
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures first_message_text_matches(text, limit, result)))]
pub fn valid_first_message_text(text: &str, limit: usize) -> bool {
    text.as_bytes().len() <= limit
        && text.chars().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(result: bool => ensures result == !scalar.is_whitespace()))]
            |scalar: char| !scalar.is_whitespace(),
        )
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum FirstMessageFormat<'a> {
    Record(&'a FirstMessageRecordView<'a>, Option<&'a str>),
    Failure(&'a FirstMessageFailureShape<'a>),
}

// Rule — Check a record's bounded text, exact digest and recorded times, or
// the bounded descriptions and recorded time of an independent failure.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures first_message_format_matches(input, result)))]
pub fn valid_first_message_format(input: FirstMessageFormat<'_>) -> bool {
    let failure = match input {
        FirstMessageFormat::Failure(failure) => Some(failure),
        FirstMessageFormat::Record(record, computed_digest) => {
            let Some(digest) = computed_digest else {
                return false;
            };
            if !valid_first_message_text(record.origin_key, MAX_FIRST_MESSAGE_ORIGIN_KEY_BYTES)
                || !valid_first_message_text(record.text, MAX_FIRST_MESSAGE_BYTES)
                || digest != record.payload_sha256
            {
                return false;
            }
            let delivery = &record.delivery;
            let recorded_times = [
                Some(record.queued_at),
                delivery.dispatch_fenced_at,
                delivery.write_confirmed_at,
                delivery.execution_observed_at,
                delivery.completed_at,
                delivery.failed_at,
            ];
            let mut next = 0;
            #[cfg_attr(verus_keep_ghost, verus_spec(
                invariant next <= recorded_times.len(),
                    input == FirstMessageFormat::Record(record, computed_digest),
                    delivery == &record.delivery,
                    recorded_times@[0] == Some(record.queued_at),
                    recorded_times@[1] == delivery.dispatch_fenced_at,
                    recorded_times@[2] == delivery.write_confirmed_at,
                    recorded_times@[3] == delivery.execution_observed_at,
                    recorded_times@[4] == delivery.completed_at,
                    recorded_times@[5] == delivery.failed_at,
                    forall|i: int| 0 <= i < next ==> first_message_optional_time(#[trigger] recorded_times@[i]),
                decreases recorded_times.len() - next,
            ))]
            while next < recorded_times.len() {
                if let Some(time) = recorded_times[next] {
                    if seconds_from_rfc3339(time).is_none() {
                        #[cfg(verus_keep_ghost)]
                        ::vstd::prelude::proof! {
                            assert(recorded_times@[next as int] == Some(time));
                            assert(!first_message_optional_time(recorded_times@[next as int]));
                            assert(next < 6);
                            assert(
                                !first_message_timestamp(record.queued_at)
                                || !first_message_optional_time(record.delivery.dispatch_fenced_at)
                                || !first_message_optional_time(record.delivery.write_confirmed_at)
                                || !first_message_optional_time(record.delivery.execution_observed_at)
                                || !first_message_optional_time(record.delivery.completed_at)
                                || !first_message_optional_time(record.delivery.failed_at)
                            );
                            reveal(first_message_format_matches);
                            assert(first_message_format_matches(input, false));
                        }
                        return false;
                    }
                }
                next += 1;
            }
            delivery.failure.as_ref()
        }
    };
    match failure {
        Some(failure) => {
            valid_first_message_text(failure.code, 128)
                && valid_first_message_text(failure.detail, 4 * 1024)
                && seconds_from_rfc3339(failure.occurred_at).is_some()
        }
        None => true,
    }
}

// Rule — A stored record is refused for its text, digest or times first, and then for the evidence of its delivery state.
#[cfg_attr(verus_keep_ghost, verus_spec(checked => ensures first_message_record_rule(record, computed_digest, checked)))]
pub fn checked_first_message(
    record: &FirstMessageRecordView<'_>,
    computed_digest: Option<&str>,
) -> Result<(), SandboxModelError> {
    if !valid_first_message_format(FirstMessageFormat::Record(record, computed_digest)) {
        return Err(SandboxModelError::InvalidValue {
            field: "agent.conversation.first_message",
        });
    }
    if !valid_first_message_shape(&record.delivery) {
        return Err(SandboxModelError::InvalidValue {
            field: "agent.conversation.first_message.state",
        });
    }
    Ok(())
}

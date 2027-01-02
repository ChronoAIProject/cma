//! Pure decisions over the error evidence received by the transaction wrapper.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DriverCodeSource {
    Command(i32),
    Write(i32),
    WriteConcern(i32),
    Other,
}

/// Rule — Report the original signed code from a command, write, or write concern error and none otherwise.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reported_driver_code_rule(source, result)))]
pub fn reported_driver_code(source: DriverCodeSource) -> Option<i32> {
    match source {
        DriverCodeSource::Command(code)
        | DriverCodeSource::Write(code)
        | DriverCodeSource::WriteConcern(code) => Some(code),
        DriverCodeSource::Other => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DuplicateKeySource {
    Write(i32),
    Command(i32),
    Batch {
        codes: Vec<i32>,
        write_concern_failed: bool,
        has_source_error: bool,
    },
    WriteConcern,
    Other,
}

/// Rule — Require code 11000 on a command or single write, or on every member of a nonempty batch with no write concern or additional driver error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures duplicate_key_rule(source, result)))]
pub fn duplicate_key(source: DuplicateKeySource) -> bool {
    match &source {
        DuplicateKeySource::Write(code) | DuplicateKeySource::Command(code) => {
            *code == DUPLICATE_KEY
        }
        DuplicateKeySource::Batch {
            codes,
            write_concern_failed,
            has_source_error,
        } => {
            if *write_concern_failed || *has_source_error || codes.is_empty() {
                return false;
            }

            let mut index = 0;
            #[cfg_attr(verus_keep_ghost, verus_spec(
                invariant index <= codes.len(),
                    source == (DuplicateKeySource::Batch {
                        codes: *codes,
                        write_concern_failed: *write_concern_failed,
                        has_source_error: *has_source_error,
                    }),
                    !*write_concern_failed, !*has_source_error, codes.len() > 0,
                    forall |i: int| 0 <= i < index ==> #[trigger] codes@[i] == DUPLICATE_KEY,
                decreases codes.len() - index,
            ))]
            while index < codes.len() {
                if codes[index] != DUPLICATE_KEY {
                    #[cfg(verus_keep_ghost)]
                    ::vstd::prelude::proof! {
                        assert(codes@[index as int] != 11_000);
                        assert(!(forall |i: int| 0 <= i < codes@.len() ==> #[trigger] codes@[i] == 11_000));
                    }
                    return false;
                }
                index += 1;
            }
            true
        }
        DuplicateKeySource::WriteConcern | DuplicateKeySource::Other => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum FailureLabel {
    Unknown,
    Transient,
    Failed,
}

/// Rule — An unknown commit label wins over a transient transaction label.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures failure_label_rule(unknown, transient, result)))]
pub fn failure_label(unknown: bool, transient: bool) -> FailureLabel {
    if unknown {
        FailureLabel::Unknown
    } else if transient {
        FailureLabel::Transient
    } else {
        FailureLabel::Failed
    }
}

/// Rule — Tag the original error as unknown first, then transient, or otherwise failed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures commit_failure_rule(unknown, transient, error, result)))]
pub fn commit_failure<E>(unknown: bool, transient: bool, error: E) -> CommitFailure<E> {
    match failure_label(unknown, transient) {
        FailureLabel::Unknown => CommitFailure::Unknown(error),
        FailureLabel::Transient => CommitFailure::Transient(error),
        FailureLabel::Failed => CommitFailure::Failed(error),
    }
}

/// Rule — A body retry needs a known outcome and a transient label or duplicate key.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures body_retry_rule(unknown, transient, duplicate, result)))]
pub fn body_retry(unknown: bool, transient: bool, duplicate: bool) -> bool {
    !unknown && (transient || duplicate)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CommitEvent<E> {
    Start,
    Reply {
        // Zero-based. A later attempt is reachable only after an unknown reply.
        attempt: usize,
        outcome: Result<(), CommitFailure<E>>,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CommitStep<E> {
    Attempt(usize),
    Repeat { next_attempt: usize, error: E },
    Done(CommitResolution<E>),
}

/// Rule — An unknown commit can repeat only before call five.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures repeat_unknown_rule(attempt, result)))]
pub fn repeat_unknown(attempt: usize) -> bool {
    attempt < COMMIT_ATTEMPTS - 1
}

/// Rule — Start at attempt zero. An unknown reply before call five requests a yield with that reply and advances the attempt. Success resolves uncertainty. Terminal errors retain their current payload, and later failures report uncertainty.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures commit_step_rule(event, result)))]
pub fn commit_step<E>(event: CommitEvent<E>) -> CommitStep<E> {
    let (attempt, outcome) = match event {
        CommitEvent::Start => return CommitStep::Attempt(0),
        CommitEvent::Reply { attempt, outcome } => (attempt, outcome),
    };
    let (transient, error) = match outcome {
        Ok(()) => return CommitStep::Done(CommitResolution::Committed),
        Err(CommitFailure::Unknown(error)) => {
            return if repeat_unknown(attempt) {
                CommitStep::Repeat {
                    next_attempt: attempt + 1,
                    error,
                }
            } else {
                CommitStep::Done(CommitResolution::Unknown(error))
            };
        }
        Err(CommitFailure::Transient(error)) => (true, error),
        Err(CommitFailure::Failed(error)) => (false, error),
    };
    // Reaching a later attempt required an earlier unknown reply.
    CommitStep::Done(if attempt != 0 {
        CommitResolution::Unknown(error)
    } else if transient {
        CommitResolution::Retry(error)
    } else {
        CommitResolution::Failed(error)
    })
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures confirmed_write_conflict_rule(source, confirmed_retry, result)))]
pub fn confirmed_write_conflict(source: DriverCodeSource, confirmed_retry: bool) -> bool {
    matches!(
        source,
        DriverCodeSource::Command(112) | DriverCodeSource::Write(112)
    ) && confirmed_retry
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AbortReplyValue {
    Int32(i32),
    Int64(i64),
    DoubleBits(u64),
    Other,
}

/// IEEE 754 binary64 representation of exactly 1.0.
#[cfg_attr(verus_keep_ghost, verus_verify)]
const DOUBLE_ONE: u64 = 0x3ff0_0000_0000_0000;

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures abort_acknowledged_rule(concern, labels, value, result)))]
pub fn abort_acknowledged(concern: bool, labels: bool, value: AbortReplyValue) -> bool {
    !concern
        && !labels
        && match value {
            AbortReplyValue::Int32(value) => value == 1,
            AbortReplyValue::Int64(value) => value == 1,
            AbortReplyValue::DoubleBits(bits) => bits == DOUBLE_ONE,
            AbortReplyValue::Other => false,
        }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures transaction_already_aborted_rule(source, unknown, result)))]
pub fn transaction_already_aborted(source: DriverCodeSource, unknown: bool) -> bool {
    !unknown && matches!(source, DriverCodeSource::Command(251))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(super) const COMMIT_ATTEMPTS: usize = 5;
// MongoDB server error codes: https://www.mongodb.com/docs/manual/reference/error-codes/
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(super) const DUPLICATE_KEY: i32 = 11_000;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CommitResolution<E> {
    Committed,
    Retry(E),
    Unknown(E),
    Failed(E),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CommitFailure<E> {
    Unknown(E),
    Transient(E),
    Failed(E),
}

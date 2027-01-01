//! Selection and release of a receipt for durably committed Agent output.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("output_receipt_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OutputSource<'a> {
    pub stream: &'a str,
    pub cursor: u64,
    pub conversation: &'a str,
    pub digest: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReceiptChoice {
    Current,
    Pending,
    Missing,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures exact_output_source_rule(expected, candidate, result)))]
pub fn exact_output_source(expected: OutputSource<'_>, candidate: OutputSource<'_>) -> bool {
    expected.stream == candidate.stream
        && expected.cursor == candidate.cursor
        && expected.conversation == candidate.conversation
        && expected.digest == candidate.digest
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures output_receipt_choice_rule(committed, current, pending, result)))]
pub fn output_receipt_choice(
    committed: OutputSource<'_>,
    current: Option<OutputSource<'_>>,
    pending: Option<OutputSource<'_>>,
) -> ReceiptChoice {
    match current {
        Some(source) if exact_output_source(committed, source) => ReceiptChoice::Current,
        _ => match pending {
            Some(source) if exact_output_source(committed, source) => ReceiptChoice::Pending,
            _ => ReceiptChoice::Missing,
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures clears_acknowledged_output_rule(acknowledged, pending, result)))]
pub fn clears_acknowledged_output(
    acknowledged: OutputSource<'_>,
    pending: Option<OutputSource<'_>>,
) -> bool {
    let Some(pending) = pending else {
        return false;
    };
    pending.stream == acknowledged.stream && pending.cursor <= acknowledged.cursor
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures keeps_newest_output_rule(pending, received, result)))]
pub fn keeps_newest_output(pending: Option<u64>, received: u64) -> bool {
    match pending {
        None => true,
        Some(retained) => retained < received,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetainedOutputStream {
    Remember,
    Continue,
    Refuse,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_output_stream_rule(expected, received, stream, retained, result)))]
pub fn retained_output_stream(
    expected: &str,
    received: &str,
    stream: u128,
    retained: Option<u128>,
) -> RetainedOutputStream {
    if received != expected || stream == 0 {
        return RetainedOutputStream::Refuse;
    }
    match retained {
        None => RetainedOutputStream::Remember,
        Some(original) if original == stream => RetainedOutputStream::Continue,
        Some(_) => RetainedOutputStream::Refuse,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires one_queued_progress_observation(opening, buffered, tool_progress),
    ensures poll_queued_progress_rule(opening, buffered, tool_progress, result),
))]
pub fn poll_queued_progress(
    opening: bool,
    buffered: impl FnOnce() -> bool,
    tool_progress: impl FnOnce() -> bool,
) -> bool {
    !opening && buffered() && tool_progress()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutputWait<Deadline> {
    Complete,
    Receive,
    FlushAt(Deadline),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures output_wait_rule(&deadline, pending, &result)))]
pub fn output_wait<Deadline>(deadline: Option<Deadline>, pending: bool) -> OutputWait<Deadline> {
    match deadline {
        Some(at) => OutputWait::FlushAt(at),
        None if pending => OutputWait::Receive,
        None => OutputWait::Complete,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures flush_before_untracked_rule(has_receipt, pending, result)))]
pub fn flush_before_untracked(has_receipt: bool, pending: bool) -> bool {
    !has_receipt && pending
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum OutputCommit<Source, Receipt> {
    CapacityExceeded,
    Acknowledge(Source),
    Buffer(Receipt),
    Complete,
}

// Rule — A capacity failure refuses the output before any acknowledgement. Otherwise a commit takes precedence over buffering.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures output_commit_rule(capacity, committed, received, result)))]
pub fn output_commit<S, R>(
    capacity: bool,
    committed: Option<S>,
    received: Option<R>,
) -> OutputCommit<S, R> {
    if capacity {
        return OutputCommit::CapacityExceeded;
    }
    match committed {
        Some(source) => OutputCommit::Acknowledge(source),
        None => match received {
            Some(receipt) => OutputCommit::Buffer(receipt),
            None => OutputCommit::Complete,
        },
    }
}

// Rule — Any appended TurnFailed with the exact capacity reason wins before acknowledgement or buffering.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures output_batch_commit_rule(appended@, capacity_reason, committed, received, result)))]
pub fn output_batch_commit<S, R>(
    appended: &[Option<&str>],
    capacity_reason: &str,
    committed: Option<S>,
    received: Option<R>,
) -> OutputCommit<S, R> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            0 <= index <= appended.len(),
            forall |i: int| 0 <= i < index ==>
                !output_capacity_failure_rule(#[trigger] appended@[i], capacity_reason, true),
        decreases appended.len() - index,
    ))]
    while index < appended.len() {
        if output_capacity_failure(appended[index], capacity_reason) {
            return output_commit(true, committed, received);
        }
        index += 1;
    }
    output_commit(false, committed, received)
}

// Rule — Only an appended TurnFailed with the exact Store capacity reason prevents acknowledgement.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures output_capacity_failure_rule(turn_failure, capacity_reason, result)))]
pub fn output_capacity_failure(turn_failure: Option<&str>, capacity_reason: &str) -> bool {
    match turn_failure {
        Some(reason) => reason == capacity_reason,
        None => false,
    }
}

// Rule — Only a fully recorded batch lets the current attachment continue receiving output.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures output_batch_completed_rule(recorded, result)))]
pub fn output_batch_completed<E>(recorded: Result<bool, E>) -> bool {
    matches!(recorded, Ok(true))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum OutputStoreError<'a, E> {
    Unavailable(&'a str),
    Refused(E),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum OutputStoreAction<'a, T, E> {
    Use(T),
    Retry(&'a str),
    Refuse(E),
}

// Rule — Retry only Store Unavailable with its exact detail. Keep any other result unchanged.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures output_store_action_rule(observed, result)))]
pub fn output_store_action<T, E>(
    observed: Result<T, OutputStoreError<'_, E>>,
) -> OutputStoreAction<'_, T, E> {
    match observed {
        Ok(value) => OutputStoreAction::Use(value),
        Err(OutputStoreError::Unavailable(detail)) => OutputStoreAction::Retry(detail),
        Err(OutputStoreError::Refused(error)) => OutputStoreAction::Refuse(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RecordingScope<Owner> {
    Unscoped,
    Scoped(Owner),
}

// Rule — When an owner was captured, the recording must run through that same owner.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recording_scope_rule(owner, result)))]
pub fn recording_scope<Owner>(owner: Option<Owner>) -> RecordingScope<Owner> {
    match owner {
        None => RecordingScope::Unscoped,
        Some(owner) => RecordingScope::Scoped(owner),
    }
}

verus! {

pub open spec fn exact_output_source_rule(expected: OutputSource, candidate: OutputSource, result: bool) -> bool {
    result <==> (
        expected.stream@, expected.cursor, expected.conversation@, expected.digest@
    ) == (
        candidate.stream@, candidate.cursor, candidate.conversation@, candidate.digest@
    )
}

pub open spec fn output_receipt_choice_rule(
    committed: OutputSource, current: Option<OutputSource>, pending: Option<OutputSource>, result: ReceiptChoice,
) -> bool {
    let has_current = current matches Some(source) && exact_output_source_rule(committed, source, true);
    let has_pending = pending matches Some(source) && exact_output_source_rule(committed, source, true);
    match result {
        ReceiptChoice::Current => has_current,
        ReceiptChoice::Pending => !has_current && has_pending,
        ReceiptChoice::Missing => !has_current && !has_pending,
    }
}

pub open spec fn clears_acknowledged_output_rule(
    acknowledged: OutputSource, pending: Option<OutputSource>, result: bool,
) -> bool {
    result <==> (pending matches Some(retained)
        && retained.stream@ == acknowledged.stream@
        && retained.cursor as nat <= acknowledged.cursor as nat)
}

pub open spec fn keeps_newest_output_rule(pending: Option<u64>, received: u64, result: bool) -> bool {
    !result <==> (pending matches Some(original) && original >= received)
}

pub open spec fn retained_output_stream_rule(
    expected: &str, received: &str, stream: u128, retained: Option<u128>, result: RetainedOutputStream,
) -> bool {
    let same_conversation = expected@ == received@ && stream != 0;
    match result {
        RetainedOutputStream::Remember => same_conversation && retained is None,
        RetainedOutputStream::Continue => same_conversation && retained == Some(stream),
        RetainedOutputStream::Refuse => !same_conversation || (retained matches Some(original) && original != stream),
    }
}

#[verifier::prophetic]
pub open spec fn one_queued_progress_observation<Buffered: FnOnce() -> bool, Progress: FnOnce() -> bool>(
    opening: bool, buffered: Buffered, tool_progress: Progress,
) -> bool {
    (!opening ==> buffered.requires(()) && buffered.ensures((), true) != buffered.ensures((), false))
        && (!opening && buffered.ensures((), true) ==>
            tool_progress.requires(()) && tool_progress.ensures((), true) != tool_progress.ensures((), false))
}

#[verifier::prophetic]
pub open spec fn poll_queued_progress_rule<Buffered: FnOnce() -> bool, Progress: FnOnce() -> bool>(
    opening: bool, buffered: Buffered, tool_progress: Progress, result: bool,
) -> bool {
    result <==> !opening && buffered.ensures((), true) && tool_progress.ensures((), true)
}

pub open spec fn output_wait_rule<Deadline>(
    deadline: &Option<Deadline>, pending: bool, result: &OutputWait<Deadline>,
) -> bool {
    match result {
        OutputWait::Complete => deadline is None && !pending,
        OutputWait::Receive => deadline is None && pending,
        OutputWait::FlushAt(at) => deadline matches Some(original) && original == at,
    }
}

pub open spec fn flush_before_untracked_rule(has_receipt: bool, pending: bool, result: bool) -> bool {
    result <==> pending && !has_receipt
}


pub open spec fn output_commit_rule<S, R>(
    capacity: bool, committed: Option<S>, received: Option<R>, result: OutputCommit<S, R>,
) -> bool {
    match result {
        OutputCommit::CapacityExceeded => capacity,
        OutputCommit::Acknowledge(source) => !capacity && committed == Some(source),
        OutputCommit::Buffer(receipt) => !capacity && committed is None && received == Some(receipt),
        OutputCommit::Complete => !capacity && committed is None && received is None,
    }
}

pub open spec fn output_batch_commit_rule<S, R>(
    appended: Seq<Option<&str>>,
    capacity_reason: &str,
    committed: Option<S>,
    received: Option<R>,
    result: OutputCommit<S, R>,
) -> bool {
    let capacity = exists |i: int| 0 <= i < appended.len()
        && output_capacity_failure_rule(#[trigger] appended[i], capacity_reason, true);
    output_commit_rule(capacity, committed, received, result)
}

pub open spec fn output_capacity_failure_rule(turn_failure: Option<&str>, capacity_reason: &str, result: bool) -> bool {
    result <==> (turn_failure matches Some(reason) && reason@ == capacity_reason@)
}

pub open spec fn output_batch_completed_rule<E>(recorded: Result<bool, E>, result: bool) -> bool {
    result <==> recorded == Ok(true)
}

pub open spec fn output_store_action_rule<T, E>(
    observed: Result<T, OutputStoreError<'_, E>>, result: OutputStoreAction<'_, T, E>,
) -> bool {
    match result {
        OutputStoreAction::Use(value) => observed == Ok(value),
        OutputStoreAction::Retry(detail) => observed == Err(OutputStoreError::Unavailable(detail)),
        OutputStoreAction::Refuse(error) => observed == Err(OutputStoreError::Refused(error)),
    }
}

pub open spec fn recording_scope_rule<Owner>(owner: Option<Owner>, result: RecordingScope<Owner>) -> bool {
    match result {
        RecordingScope::Unscoped => owner is None,
        RecordingScope::Scoped(retained) => owner == Some(retained),
    }
}

}

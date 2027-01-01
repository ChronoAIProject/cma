use cma_conversation_service::output_receipt_rules::{
    output_batch_commit, output_batch_completed, output_capacity_failure, output_commit, output_store_action,
    recording_scope, OutputCommit, OutputStoreAction, OutputStoreError, RecordingScope,
    clears_acknowledged_output, exact_output_source, keeps_newest_output, output_receipt_choice,
    retained_output_stream, OutputSource, ReceiptChoice, RetainedOutputStream, flush_before_untracked,
    one_queued_progress_observation, output_wait, poll_queued_progress, poll_queued_progress_rule, OutputWait,
};
use vstd::prelude::*;

verus! {

pub fn check_exact_output_source() {
    let committed = OutputSource { stream: "stream-a", cursor: 7, conversation: "conv-a", digest: "digest-a" };
    let other_stream = exact_output_source(committed, OutputSource { stream: "stream-b", ..committed });
    let other_cursor = exact_output_source(committed, OutputSource { cursor: 8, ..committed });
    let other_conversation = exact_output_source(committed, OutputSource { conversation: "conv-b", ..committed });
    let other_digest = exact_output_source(committed, OutputSource { digest: "digest-b", ..committed });
    let exact = exact_output_source(committed, committed);
    assert(exact && !other_stream && !other_cursor && !other_conversation && !other_digest); // checks exact_output_source_rule with check_exact_output_source in output_receipt_rules::every_source_field_must_match
}

pub fn check_output_receipt_choice() {
    let committed = OutputSource { stream: "stream-a", cursor: 7, conversation: "conv-a", digest: "digest-a" };
    let other = OutputSource { digest: "digest-b", ..committed };
    let both = output_receipt_choice(committed, Some(committed), Some(committed));
    let pending = output_receipt_choice(committed, Some(other), Some(committed));
    let absent = output_receipt_choice(committed, Some(other), None);
    assert(both == ReceiptChoice::Current && pending == ReceiptChoice::Pending && absent == ReceiptChoice::Missing); // checks output_receipt_choice_rule with check_output_receipt_choice in output_receipt_rules::current_exact_receipt_precedes_pending
}

pub fn check_clears_acknowledged_output() {
    let committed = OutputSource { stream: "stream-a", cursor: 7, conversation: "conv-a", digest: "digest-a" };
    let at_cursor = clears_acknowledged_output(committed, Some(committed));
    let earlier = clears_acknowledged_output(committed, Some(OutputSource { cursor: 6, digest: "earlier", ..committed }));
    let later = clears_acknowledged_output(committed, Some(OutputSource { cursor: 8, ..committed }));
    let other = clears_acknowledged_output(committed, Some(OutputSource { stream: "stream-b", cursor: 6, ..committed }));
    let absent = clears_acknowledged_output(committed, None);
    assert(at_cursor && earlier && !later && !other && !absent); // checks clears_acknowledged_output_rule with check_clears_acknowledged_output in output_receipt_rules::only_clears_the_acknowledged_stream_through_the_cursor
}

pub fn check_keeps_newest_output() {
    let empty = keeps_newest_output(None, 7);
    let newer = keeps_newest_output(Some(6), 7);
    let duplicate = keeps_newest_output(Some(7), 7);
    let reordered = keeps_newest_output(Some(8), 7);
    assert(empty && newer && !duplicate && !reordered); // checks keeps_newest_output_rule with check_keeps_newest_output in output_receipt_rules::only_replaces_with_a_strictly_higher_cursor
}

pub fn check_retained_output_stream() {
    let first = retained_output_stream("conv-a", "conv-a", 5, None);
    let same = retained_output_stream("conv-a", "conv-a", 5, Some(5));
    let other = retained_output_stream("conv-a", "conv-a", 5, Some(6));
    let wrong_conversation = retained_output_stream("conv-a", "conv-b", 5, None);
    let nil = retained_output_stream("conv-a", "conv-a", 0, None);
    assert(first is Remember && same is Continue && other is Refuse && wrong_conversation is Refuse && nil is Refuse); // checks retained_output_stream_rule with check_retained_output_stream in output_receipt_rules::requires_the_same_conversation_and_non_nil_stream
}

pub fn check_poll_queued_progress() {
    let yes = || -> (answer: bool) ensures answer { true };
    let no = || -> (answer: bool) ensures !answer { false };
    let opening = poll_queued_progress(true, yes, yes);
    let fresh = poll_queued_progress(false, no, yes);
    let other_update = poll_queued_progress(false, yes, no);
    let coalesce = poll_queued_progress(false, yes, yes);
    assert(!opening && !fresh && !other_update && coalesce); // checks poll_queued_progress_rule with check_poll_queued_progress in output_receipt_rules::only_reads_queued_progress_when_coalescing_is_possible
}

proof fn queued_progress_has_one_result<Buffered: FnOnce() -> bool, Progress: FnOnce() -> bool>(
    opening: bool, buffered: Buffered, progress: Progress, first: bool, second: bool,
)
    requires
        one_queued_progress_observation(opening, buffered, progress),
        poll_queued_progress_rule(opening, buffered, progress, first),
        poll_queued_progress_rule(opening, buffered, progress, second),
    ensures first == second,
{}

pub fn check_output_wait() {
    let empty = output_wait::<u32>(None, false);
    let pending = output_wait::<u32>(None, true);
    let timed = output_wait(Some(17u32), false);
    let pending_timed = output_wait(Some(23u32), true);
    assert(empty is Complete && pending is Receive && timed == OutputWait::FlushAt(17u32) && pending_timed == OutputWait::FlushAt(23u32)); // checks output_wait_rule with check_output_wait in output_receipt_rules::keeps_the_original_flush_deadline_before_other_waits
}

pub fn check_flush_before_untracked() {
    let due = flush_before_untracked(false, true);
    let untracked = flush_before_untracked(false, false);
    let has_receipt = flush_before_untracked(true, true);
    assert(due && !untracked && !has_receipt); // checks flush_before_untracked_rule with check_flush_before_untracked in output_receipt_rules::flushes_only_pending_output_before_an_untracked_update
}


pub fn check_output_commit_capacity_precedes_receipts(source: u64) {
    let full = output_commit(true, Some(source), Some(9u32));
    let both = output_commit(false, Some(source), Some(9u32));
    let later = output_commit(false, None::<u64>, Some(9u32));
    let absent = output_commit(false, None::<u64>, None::<u32>);
    assert(full is CapacityExceeded && both == OutputCommit::Acknowledge(source) && later == OutputCommit::Buffer(9u32) && absent is Complete); // checks output_commit_rule with check_output_commit_capacity_precedes_receipts in output_receipt_rules::refuses_capacity_before_acknowledging_or_buffering
}

pub fn check_output_capacity_failure_is_exact() {
    let full = output_capacity_failure(Some("capacity"), "capacity");
    let other = output_capacity_failure(Some("blocked"), "capacity");
    let missing = output_capacity_failure(None, "capacity");
    proof { reveal_strlit("capacity"); reveal_strlit("blocked"); }
    assert(full && !other && !missing); // checks output_capacity_failure_rule with check_output_capacity_failure_is_exact in output_receipt_rules::every_capacity_failure_names_the_original_reason
}

pub fn check_output_batch_completion_keeps_closed_and_failed_distinct() {
    let complete = output_batch_completed::<u64>(Ok(true));
    let closed = output_batch_completed::<u64>(Ok(false));
    let failed = output_batch_completed(Err(19u64));
    assert(complete && !closed && !failed); // checks output_batch_completed_rule with check_output_batch_completion_keeps_closed_and_failed_distinct in output_receipt_rules::only_the_completed_batch_keeps_recording
}

pub fn check_output_store_action_keeps_the_original_detail() {
    let committed = output_store_action::<u64, u32>(Ok(17));
    let unavailable = output_store_action::<u64, u32>(Err(OutputStoreError::Unavailable("transient")));
    let refused = output_store_action::<u64, u32>(Err(OutputStoreError::Refused(71)));
    assert(committed == OutputStoreAction::Use(17u64) && unavailable == OutputStoreAction::Retry("transient") && refused == OutputStoreAction::Refuse(71u32)); // checks output_store_action_rule with check_output_store_action_keeps_the_original_detail in output_receipt_rules::retry_keeps_the_exact_error_detail_and_refuses_other_errors
}

pub fn check_recording_scope_preserves_the_owner(owner: u64) {
    let owned = recording_scope(Some(owner));
    let unscoped = recording_scope::<u64>(None);
    assert(owned == RecordingScope::Scoped(owner) && unscoped is Unscoped); // checks recording_scope_rule with check_recording_scope_preserves_the_owner in output_receipt_rules::owned_recording_keeps_the_original_scope
}

pub fn batch_capacity_precedes_acknowledgement_even_when_the_match_is_later() {
    let late = output_batch_commit(&[Some("other"), None, Some("capacity")], "capacity", Some(17u64), Some(29u32));
    let early = output_batch_commit(&[Some("capacity"), Some("other")], "capacity", Some(17u64), Some(29u32));
    let unmatched = output_batch_commit(&[None, Some("other")], "capacity", Some(17u64), Some(29u32));
    let empty = output_batch_commit(&[], "capacity", None::<u64>, Some(29u32));
    proof { reveal_strlit("capacity"); reveal_strlit("other"); }
    assert(late == OutputCommit::CapacityExceeded && early == OutputCommit::CapacityExceeded
        && unmatched == OutputCommit::Acknowledge(17) && empty == OutputCommit::Buffer(29)); // checks output_batch_commit_rule with batch_capacity_precedes_acknowledgement_even_when_the_match_is_later in output_receipt_rules::batch_capacity_precedes_acknowledgement_even_when_the_match_is_later
}

}

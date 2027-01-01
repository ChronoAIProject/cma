use cma_conversation_service::output_receipt_rules::{
    output_batch_commit, output_batch_completed, output_capacity_failure, output_commit, output_store_action,
    recording_scope, OutputCommit, OutputStoreAction, OutputStoreError, RecordingScope,
    clears_acknowledged_output, exact_output_source, keeps_newest_output, output_receipt_choice,
    retained_output_stream, OutputSource, ReceiptChoice, RetainedOutputStream, flush_before_untracked,
    output_wait, poll_queued_progress, OutputWait,
};

const COMMITTED: OutputSource<'static> = OutputSource {
    stream: "stream-a",
    cursor: 7,
    conversation: "conv-a",
    digest: "digest-a",
};

#[test]
fn every_source_field_must_match() {
    assert!(exact_output_source(COMMITTED, COMMITTED));
    for mismatch in [
        OutputSource { stream: "stream-b", ..COMMITTED },
        OutputSource { cursor: 8, ..COMMITTED },
        OutputSource { conversation: "conv-b", ..COMMITTED },
        OutputSource { digest: "digest-b", ..COMMITTED },
    ] {
        assert!(!exact_output_source(COMMITTED, mismatch));
    }
}

#[test]
fn current_exact_receipt_precedes_pending() {
    let other = OutputSource { digest: "digest-b", ..COMMITTED };
    assert_eq!(output_receipt_choice(COMMITTED, Some(COMMITTED), Some(COMMITTED)), ReceiptChoice::Current);
    assert_eq!(output_receipt_choice(COMMITTED, Some(other), Some(COMMITTED)), ReceiptChoice::Pending);
    assert_eq!(output_receipt_choice(COMMITTED, Some(other), None), ReceiptChoice::Missing);
}

#[test]
fn only_clears_the_acknowledged_stream_through_the_cursor() {
    assert!(clears_acknowledged_output(COMMITTED, Some(COMMITTED)));
    assert!(clears_acknowledged_output(COMMITTED, Some(OutputSource { cursor: 6, digest: "earlier", ..COMMITTED })));
    assert!(!clears_acknowledged_output(COMMITTED, Some(OutputSource { cursor: 8, ..COMMITTED })));
    assert!(!clears_acknowledged_output(COMMITTED, Some(OutputSource { stream: "stream-b", cursor: 6, ..COMMITTED })));
    assert!(!clears_acknowledged_output(COMMITTED, None));
}

#[test]
fn only_replaces_with_a_strictly_higher_cursor() {
    assert!(keeps_newest_output(None, 7));
    assert!(keeps_newest_output(Some(6), 7));
    assert!(!keeps_newest_output(Some(7), 7));
    assert!(!keeps_newest_output(Some(8), 7));
}

#[test]
fn requires_the_same_conversation_and_non_nil_stream() {
    assert_eq!(retained_output_stream("conv-a", "conv-a", 5, None), RetainedOutputStream::Remember);
    assert_eq!(retained_output_stream("conv-a", "conv-a", 5, Some(5)), RetainedOutputStream::Continue);
    assert_eq!(retained_output_stream("conv-a", "conv-a", 5, Some(6)), RetainedOutputStream::Refuse);
    assert_eq!(retained_output_stream("conv-a", "conv-b", 5, None), RetainedOutputStream::Refuse);
    assert_eq!(retained_output_stream("conv-a", "conv-a", 0, None), RetainedOutputStream::Refuse);
}

#[test]
fn only_reads_queued_progress_when_coalescing_is_possible() {
    assert!(!poll_queued_progress(true, || panic!("opening hold"), || panic!("opening hold")));
    assert!(!poll_queued_progress(false, || false, || panic!("no buffered output")));
    assert!(!poll_queued_progress(false, || true, || false));
    assert!(poll_queued_progress(false, || true, || true));
}

#[test]
fn keeps_the_original_flush_deadline_before_other_waits() {
    assert_eq!(output_wait(None::<u32>, false), OutputWait::Complete);
    assert_eq!(output_wait(None::<u32>, true), OutputWait::Receive);
    assert_eq!(output_wait(Some(17), false), OutputWait::FlushAt(17));
    assert_eq!(output_wait(Some(23), true), OutputWait::FlushAt(23));
}

#[test]
fn flushes_only_pending_output_before_an_untracked_update() {
    assert!(flush_before_untracked(false, true));
    assert!(!flush_before_untracked(false, false));
    assert!(!flush_before_untracked(true, true));
    assert!(!flush_before_untracked(true, false));
}

#[test]
fn refuses_capacity_before_acknowledging_or_buffering() {
    assert_eq!(output_commit(true, Some(17u64), Some(19u32)), OutputCommit::CapacityExceeded);
    assert_eq!(output_commit(false, Some(17u64), Some(19u32)), OutputCommit::Acknowledge(17));
    assert_eq!(output_commit(false, None::<u64>, Some(19u32)), OutputCommit::Buffer(19));
    assert_eq!(output_commit(false, None::<u64>, None::<u32>), OutputCommit::Complete);
}

#[test]
fn every_capacity_failure_names_the_original_reason() {
    assert!(output_capacity_failure(Some("capacity"), "capacity"));
    assert!(!output_capacity_failure(Some("capacity-other"), "capacity"));
    assert!(!output_capacity_failure(None, "capacity"));
}

#[test]
fn only_the_completed_batch_keeps_recording() {
    assert!(output_batch_completed::<u64>(Ok(true)));
    assert!(!output_batch_completed::<u64>(Ok(false)));
    assert!(!output_batch_completed(Err(29u64)));
}

#[test]
fn retry_keeps_the_exact_error_detail_and_refuses_other_errors() {
    assert_eq!(output_store_action::<u64, u32>(Ok(17)), OutputStoreAction::Use(17));
    assert_eq!(output_store_action::<u64, u32>(Err(OutputStoreError::Unavailable("busy"))), OutputStoreAction::Retry("busy"));
    assert_eq!(output_store_action::<u64, u32>(Err(OutputStoreError::Refused(31))), OutputStoreAction::Refuse(31));
}

#[test]
fn owned_recording_keeps_the_original_scope() {
    assert_eq!(recording_scope(Some(31u64)), RecordingScope::Scoped(31));
    assert_eq!(recording_scope::<u64>(None), RecordingScope::Unscoped);
}

#[test]
fn batch_capacity_precedes_acknowledgement_even_when_the_match_is_later() {
    let late = output_batch_commit(&[Some("other"), None, Some("capacity")], "capacity", Some(17u64), Some(29u32));
    let early = output_batch_commit(&[Some("capacity"), Some("other")], "capacity", Some(17u64), Some(29u32));
    let unmatched = output_batch_commit(&[None, Some("other")], "capacity", Some(17u64), Some(29u32));
    let empty = output_batch_commit(&[], "capacity", None::<u64>, Some(29u32));
    assert!(late == OutputCommit::CapacityExceeded && early == OutputCommit::CapacityExceeded
        && unmatched == OutputCommit::Acknowledge(17) && empty == OutputCommit::Buffer(29));
}

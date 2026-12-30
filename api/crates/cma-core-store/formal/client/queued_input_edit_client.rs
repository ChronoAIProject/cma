use cma_core_store::queued_input_edit::rules::*;
use vstd::prelude::*;

verus! {
    fn fingerprint(expected: ExpectedFingerprint, retained: RetainedFingerprint) {
        proof! { reveal_strlit("expected"); reveal_strlit("different"); }
        let wrong = same_fingerprint(ExpectedFingerprint("expected"), RetainedFingerprint("different"));
        assert(!wrong); // checks queued_edit_fingerprint_rule with queued_input_edit_client::fingerprint in queued_input_edit::replay_requires_the_exact_retained_fingerprint
        let exact = same_fingerprint(ExpectedFingerprint("expected"), RetainedFingerprint("expected"));
        assert(exact);
        let e = expected.0;
        let r = retained.0;
        if same_fingerprint(expected, retained) { assert(e@ == r@); }
    }

    fn observation(current: Option<u64>, retained: Option<u64>) {
        let stale = observe(None::<u64>, Some(17u64));
        assert(stale == Observation::Stale); // checks queued_edit_observation_rule with queued_input_edit_client::observation in queued_input_edit::stale_observation_precedes_a_retained_receipt
        let replay = observe(Some(19u64), Some(17u64));
        assert(replay == Observation::Replay(19u64, 17u64));
        if let Observation::Replay(row, receipt) = observe(current, retained) {
            assert(current == Some(row) && retained == Some(receipt));
        }
    }

    fn revision(expected: u64, source: u64) {
        let exact = source_advanced(7, 7);
        assert(!exact); // checks queued_edit_revision_rule with queued_input_edit_client::revision in queued_input_edit::source_advance_requires_a_strictly_later_revision
        let changed = source_advanced(7, 8);
        assert(changed);
        let advanced = source_advanced(expected, source);
        assert(advanced == (source > expected));
    }

    fn lane(last: u64, order: u64) {
        let beyond = lane_contains(7, 8);
        assert(!beyond); // checks queued_edit_lane_rule with queued_input_edit_client::lane in queued_input_edit::lane_covers_orders_through_its_last_entry
        let edge = lane_contains(7, 7);
        assert(edge);
        let contained = lane_contains(last, order);
        assert(contained == (order <= last));
    }

    fn allocation(last: u64) {
        let allocated = next_order(i64::MAX as u64 - 1);
        assert(allocated == Some(i64::MAX as u64)); // checks queued_edit_next_rule with queued_input_edit_client::allocation in queued_input_edit::allocates_exactly_one_signed_lane_order
        let overflow = next_order(i64::MAX as u64);
        assert(overflow.is_none());
        if let Some(order) = next_order(last) {
            assert(order as int == last as int + 1 && order <= i64::MAX as u64);
        }
    }

    fn write_order(audit: Option<u64>) {
        let result = receipt_writes(Some(17u64));
        assert(result.0 == QueuedWrite::Resources && result.1 == QueuedWrite::SourceAndLane); // checks queued_edit_write_rule with queued_input_edit_client::write_order in queued_input_edit::receipt_is_published_after_required_fences_and_audit
        assert(result.2 == Some(QueuedWrite::Audit(17u64)) && result.3 == QueuedWrite::Receipt);
        let without_audit = receipt_writes::<u64>(None);
        assert(without_audit.2.is_none());
        let generic = receipt_writes(audit);
        assert(generic.3 == QueuedWrite::Receipt);
        if let Some(QueuedWrite::Audit(value)) = generic.2 {
            assert(audit == Some(value));
        }
    }
}

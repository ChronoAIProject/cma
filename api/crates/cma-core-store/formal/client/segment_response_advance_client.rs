use cma_core_store::segment_response_advance::rules::{
    advance_disposition, advance_proven, capture_check, capture_continuation, head_incompatible, should_read, AdvanceDisposition,
    CaptureCheck, CaptureContinuation, CaptureObservation,
};
use vstd::prelude::*;

verus! {
    fn proof_required(checked_history: Option<bool>) {
        let whole_history = advance_proven(None);
        assert(!whole_history); // checks capture_evidence_rule with segment_response_advance_client::proof_required in segment_response_advance::advance_requires_targeted_source_evidence
        let targeted = advance_proven(Some(true));
        assert(targeted);
        let observed = advance_proven(checked_history);
        assert(observed <==> checked_history == Some(true));
    }

    fn disposition(proven: bool, allowed: bool) {
        let unproved = advance_disposition(false, true);
        assert(unproved == AdvanceDisposition::SequenceConflict); // checks capture_disposition_rule with segment_response_advance_client::disposition in segment_response_advance::only_a_proved_and_allowed_advance_can_continue
        let reporting = advance_disposition(true, false);
        assert(reporting == AdvanceDisposition::CaptureAdvanced);
        let continue_capture = advance_disposition(true, true);
        assert(continue_capture == AdvanceDisposition::Continue);
        if matches!(advance_disposition(proven, allowed), AdvanceDisposition::Continue) {
            assert(proven && allowed);
        }
    }

    fn gate(sequence: u64, original: u64, revision: u64, old: u64, allowed: bool) {
        let same = capture_check(5, 5, 9, 8, false);
        assert(same == CaptureCheck::Keep); // checks capture_gate_rule with segment_response_advance_client::gate in segment_response_advance::same_cursor_and_changed_cursor_use_different_evidence
        let changed = capture_check(6, 5, 9, 8, false);
        assert(changed == CaptureCheck::ReadHistory);
        if matches!(capture_check(sequence, original, revision, old, allowed), CaptureCheck::Keep) {
            assert(sequence == original && revision != old && !allowed);
        }
    }

    fn check_read(verified_prefix: bool, potential: bool) {
        let untrusted = should_read(false, true);
        assert(!untrusted); // checks capture_read_rule with segment_response_advance_client::check_read in segment_response_advance::only_trusted_potential_advances_read_history
        let eligible = should_read(true, true);
        assert(eligible);
        if should_read(verified_prefix, potential) { assert(verified_prefix && potential); }
    }

    fn incompatible(changed: bool, potential: bool) {
        let same = head_incompatible(false, false);
        assert(!same); // checks capture_incompatible_rule with segment_response_advance_client::incompatible in segment_response_advance::a_changed_head_without_a_possible_advance_is_incompatible
        let unexplained = head_incompatible(true, false);
        let explained = head_incompatible(true, true);
        assert(unexplained && !explained);
        if head_incompatible(changed, potential) { assert(changed && !potential); }
    }

    fn continuation(allowed: bool) {
        let same = capture_continuation(CaptureObservation::Head { same: true }, allowed);
        let advanced = capture_continuation(CaptureObservation::History { proven: true }, true);
        assert(same == CaptureContinuation::Unchanged && advanced == CaptureContinuation::Advanced); // checks capture_continuation_rule with segment_response_advance_client::continuation in segment_response_advance::a_changed_head_or_unproved_history_is_a_conflict
        let changed = capture_continuation(CaptureObservation::Head { same: false }, allowed);
        let unproved = capture_continuation(CaptureObservation::History { proven: false }, allowed);
        assert(changed == CaptureContinuation::SequenceConflict && unproved == CaptureContinuation::SequenceConflict);
        let reported = capture_continuation(CaptureObservation::History { proven: true }, false);
        assert(reported == CaptureContinuation::CaptureAdvanced);
    }
}

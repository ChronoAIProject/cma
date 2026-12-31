use cma_core_store::agent_log_segments::writer_plan::{
    rollover::{
        action, append_batch_size_allowed, normal_required, RolloverAction, RolloverRefusal,
    },
    AppendCapacity, RolloverPermission, SourceFormat,
};
use vstd::prelude::*;

verus! {
    fn batch_size_keeps_the_last_slot() {
        let empty = append_batch_size_allowed(0);
        let last = append_batch_size_allowed(64);
        let over = append_batch_size_allowed(65);
        assert(empty && last && !over); // checks append_batch_size_valid with batch_size_keeps_the_last_slot in writer_rollover::batch_size_keeps_the_last_slot
    }

    fn normal_hint_requires_a_nonempty_batch_that_fits_an_empty_segment() {
        let full = (10_000, 67_108_864);
        let empty = normal_required(full, (0, 0));
        let roll = normal_required(full, (1, 1));
        let exact = normal_required((9_999, 67_108_863), (1, 1));
        let too_large = normal_required((0, 0), (1, 67_108_865));
        assert(empty == Some(false) && roll == Some(true) && exact == Some(false) && too_large is None); // checks normal_rollover_rule with normal_hint_requires_a_nonempty_batch_that_fits_an_empty_segment in writer_rollover::normal_hint_requires_a_nonempty_batch_that_fits_an_empty_segment
    }

    fn legacy_full_recovery_and_closed_admission_keep_their_order() {
        let normal = AppendCapacity::Normal;
        let legacy = SourceFormat::Legacy;
        let segmented = SourceFormat::Segmented;
        let allowed = RolloverPermission::Normal;
        let closed = RolloverPermission::Closed;
        let recovery = RolloverPermission::SegmentedRecovery;
        let full = (10_000, 67_108_864);
        let empty = (0, 0);
        let legacy_full = action(legacy, allowed, 0, normal, full, empty);
        let legacy_closed = action(legacy, closed, 0, normal, full, (10_001, 0));
        let invalid_source = action(legacy, closed, 1, normal, full, empty);
        assert(legacy_full matches Ok(RolloverAction::Seal) && legacy_closed matches Err(RolloverRefusal::AdmissionClosed) && invalid_source matches Err(RolloverRefusal::Corrupt)); // checks rollover_action_rule with legacy_full_recovery_and_closed_admission_keep_their_order in writer_rollover::legacy_full_recovery_and_closed_admission_keep_their_order
        let may_append = action(segmented, closed, 2, normal, full, empty);
        let closed_roll = action(segmented, closed, 2, normal, full, (1, 1));
        let forced = action(segmented, recovery, 2, normal, (1, 80), empty);
        let invalid_recovery = action(segmented, recovery, 2, normal, full, (1, 1));
        let oversized_recovery = action(segmented, recovery, 2, normal, full, (10_001, 0));
        let empty_recovery = action(segmented, recovery, 2, normal, empty, empty);
        let terminal = action(segmented, allowed, 2, AppendCapacity::Delete, (10_128, 1), (1, 0));
        assert(may_append matches Ok(RolloverAction::Append));
        assert(closed_roll matches Err(RolloverRefusal::AdmissionClosed));
        assert(forced matches Ok(RolloverAction::Seal));
        assert(invalid_recovery matches Err(RolloverRefusal::Corrupt));
        assert(oversized_recovery matches Err(RolloverRefusal::Capacity));
        assert(empty_recovery matches Err(RolloverRefusal::Capacity));
        assert(terminal matches Err(RolloverRefusal::Capacity));
    }
}

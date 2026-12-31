use cma_core_store::agent_log_segments::writer_plan::{
    head::{successor, HeadCoordinates, HeadRefusal},
    rollover::RolloverAction,
    SourceFormat,
};
use vstd::prelude::*;

verus! {
    fn successor_resets_only_the_active_segment_and_keeps_error_order() {
        let current = HeadCoordinates {
            active_ordinal: 4, active_start_seq: 8, revision: 13, last_seq: 12,
            active_count: 5, active_bytes: 300, lifetime_bytes: 500,
        };
        let appended = successor(current, SourceFormat::Segmented, &RolloverAction::Append, (2, 10));
        let sealed = successor(current, SourceFormat::Segmented, &RolloverAction::Seal, (2, 10));
        let legacy = successor(HeadCoordinates { revision: i64::MAX, ..current }, SourceFormat::Legacy, &RolloverAction::Append, (2, 10));
        assert(sealed matches Ok(next) && next.active_ordinal == 5 && next.active_start_seq == 13 && next.revision == 14 && next.last_seq == 14 && next.active_count == 2 && next.active_bytes == 10 && next.lifetime_bytes == 510); // checks writer_head_successor with successor_resets_only_the_active_segment_and_keeps_error_order in writer_head::successor_resets_only_the_active_segment_and_keeps_error_order
        assert(appended matches Ok(next) && next.active_ordinal == 4 && next.active_start_seq == 8 && next.revision == 14 && next.last_seq == 14 && next.active_count == 7 && next.active_bytes == 310);
        assert(legacy matches Ok(next) && next.revision == 1);
        let conflicted = HeadCoordinates { last_seq: 9_007_199_254_740_991, active_bytes: i64::MAX, ..current };
        let seq = successor(conflicted, SourceFormat::Segmented, &RolloverAction::Append, (1, 1));
        let ordinal = successor(HeadCoordinates { active_ordinal: i64::MAX, ..conflicted }, SourceFormat::Segmented, &RolloverAction::Seal, (1, 1));
        let revision = successor(HeadCoordinates { revision: i64::MAX, ..conflicted }, SourceFormat::Segmented, &RolloverAction::Append, (1, 1));
        let lifetime = successor(HeadCoordinates { lifetime_bytes: i64::MAX, ..current }, SourceFormat::Segmented, &RolloverAction::Append, (1, 1));
        assert(seq matches Err(HeadRefusal::SequenceConflict));
        assert(ordinal matches Err(HeadRefusal::Corrupt));
        assert(revision matches Err(HeadRefusal::Corrupt));
        assert(lifetime matches Err(HeadRefusal::Corrupt));
    }
}

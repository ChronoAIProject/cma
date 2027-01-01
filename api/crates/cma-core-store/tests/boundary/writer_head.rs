use cma_core_store::agent_log_segments::writer_plan::{
    head::{successor, HeadCoordinates, HeadRefusal},
    rollover::RolloverAction,
    SourceFormat,
};

#[test]
fn successor_resets_only_the_active_segment_and_keeps_error_order() {
    let current = HeadCoordinates {
        active_ordinal: 4,
        active_start_seq: 8,
        revision: 13,
        last_seq: 12,
        active_count: 5,
        active_bytes: 300,
        lifetime_bytes: 500,
    };
    assert_eq!(
        successor(
            current,
            SourceFormat::Segmented,
            &RolloverAction::Seal,
            (2, 10)
        ),
        Ok(HeadCoordinates {
            active_ordinal: 5,
            active_start_seq: 13,
            revision: 14,
            last_seq: 14,
            active_count: 2,
            active_bytes: 10,
            lifetime_bytes: 510,
        })
    );
    assert_eq!(
        successor(
            current,
            SourceFormat::Segmented,
            &RolloverAction::Append,
            (2, 10)
        ),
        Ok(HeadCoordinates {
            revision: 14,
            last_seq: 14,
            active_count: 7,
            active_bytes: 310,
            lifetime_bytes: 510,
            ..current
        })
    );
    assert_eq!(
        successor(
            HeadCoordinates {
                revision: i64::MAX,
                ..current
            },
            SourceFormat::Legacy,
            &RolloverAction::Append,
            (2, 10)
        )
        .unwrap()
        .revision,
        1
    );
    let conflicted = HeadCoordinates {
        last_seq: 9_007_199_254_740_991,
        active_bytes: i64::MAX,
        ..current
    };
    assert_eq!(
        successor(
            conflicted,
            SourceFormat::Segmented,
            &RolloverAction::Append,
            (1, 1)
        ),
        Err(HeadRefusal::SequenceConflict)
    );
    assert_eq!(
        successor(
            HeadCoordinates {
                active_ordinal: i64::MAX,
                ..conflicted
            },
            SourceFormat::Segmented,
            &RolloverAction::Seal,
            (1, 1)
        ),
        Err(HeadRefusal::Corrupt)
    );
    assert_eq!(
        successor(
            HeadCoordinates {
                revision: i64::MAX,
                ..conflicted
            },
            SourceFormat::Segmented,
            &RolloverAction::Append,
            (1, 1)
        ),
        Err(HeadRefusal::Corrupt)
    );
    assert_eq!(
        successor(
            HeadCoordinates {
                lifetime_bytes: i64::MAX,
                ..current
            },
            SourceFormat::Segmented,
            &RolloverAction::Append,
            (1, 1)
        ),
        Err(HeadRefusal::Corrupt)
    );
}

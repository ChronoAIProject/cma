use cma_usage::{
    allocation_read_rules::{
        allocation_event_batch_limit, allocation_read_admission, allocation_read_query,
        allocation_revision_bounds, AllocationReadAdmission, AllocationReadPath,
    },
    sandbox_metrics::Range,
};

#[test]
fn allocation_read_limits_preserve_overlaps_and_revision_bounds() {
    let reversed = Range { from: 11, to: 10 };
    assert!(matches!(
        allocation_read_admission(AllocationReadPath::Overlap, 1, reversed),
        AllocationReadAdmission::Read
    ));
    assert!(matches!(
        allocation_read_admission(AllocationReadPath::RevisionSeek, 0, reversed),
        AllocationReadAdmission::Busy
    ));
    assert!(matches!(
        allocation_read_admission(
            AllocationReadPath::SnapshotSlice,
            0,
            Range { from: 0, to: 60 }
        ),
        AllocationReadAdmission::Empty
    ));
    assert!(matches!(
        allocation_read_admission(
            AllocationReadPath::ColdRange,
            8,
            Range {
                from: 7,
                to: 2_592_007
            }
        ),
        AllocationReadAdmission::Read
    ));
    assert!(matches!(
        allocation_read_admission(AllocationReadPath::ColdRange, 9, Range { from: 1, to: 2 }),
        AllocationReadAdmission::Busy
    ));
    assert_eq!(
        allocation_revision_bounds(i64::MAX as u64 - 1, i64::MAX as u64),
        Some((i64::MAX - 1, i64::MAX))
    );
    assert_eq!(allocation_revision_bounds(4, 4), None);
    assert_eq!(allocation_revision_bounds(4, i64::MAX as u64 + 1), None);
}

#[test]
fn allocation_read_preserves_query_timestamps_and_sort_modes() {
    let range = Range {
        from: i64::MAX as u64 + 1,
        to: u64::MAX,
    };
    let overlap = allocation_read_query(AllocationReadPath::Overlap, range);
    assert_eq!((overlap.from, overlap.to), (i64::MIN, -1));
    assert!(!overlap.include_exact_start && !overlap.revision_seek);
    let slice = allocation_read_query(AllocationReadPath::SnapshotSlice, range);
    assert!(slice.include_exact_start && !slice.revision_seek);
    let seek = allocation_read_query(AllocationReadPath::RevisionSeek, range);
    assert!(seek.include_exact_start && seek.revision_seek);
    let cold = allocation_read_query(AllocationReadPath::ColdRange, range);
    assert!(cold.include_exact_start && !cold.revision_seek);
}

#[test]
fn allocation_read_keeps_exact_batch_caps_and_saturates_on_overflow() {
    let last = allocation_event_batch_limit(99_999, 67_108_863, 1);
    assert!(last.admitted);
    assert_eq!((last.count, last.bytes), (100_000, 67_108_864));
    assert!(!allocation_event_batch_limit(last.count, 0, 1).admitted);
    assert!(!allocation_event_batch_limit(0, last.bytes, 1).admitted);
    let overflow = allocation_event_batch_limit(usize::MAX, usize::MAX, 1);
    assert!(!overflow.admitted);
    assert_eq!((overflow.count, overflow.bytes), (usize::MAX, usize::MAX));
}

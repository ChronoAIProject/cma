use cma_core_store::agent_log_segments::writer_plan::{capacity::segment_fits, AppendCapacity};

#[test]
fn publication_categories_add_the_exact_reserves() {
    assert_eq!(AppendCapacity::Normal.limits(), (10_000, 67_108_864));
    assert_eq!(AppendCapacity::StopOrFailure.limits(), (10_064, 68_681_728));
    assert_eq!(AppendCapacity::Delete.limits(), (10_128, 69_206_016));
}

#[test]
fn segment_ceiling_includes_equality_and_refuses_overflow() {
    for (class, max_count, max_bytes) in [
        (AppendCapacity::Normal, 10_000, 67_108_864),
        (AppendCapacity::StopOrFailure, 10_064, 68_681_728),
        (AppendCapacity::Delete, 10_128, 69_206_016),
    ] {
        assert!(segment_fits(class, (max_count - 1, max_bytes - 1), (1, 1)));
        assert!(!segment_fits(class, (max_count, 0), (1, 0)));
        assert!(!segment_fits(class, (0, max_bytes), (0, 1)));
        assert!(!segment_fits(class, (i64::MAX, 0), (1, 0)));
        assert!(!segment_fits(class, (0, i64::MIN), (0, -1)));
    }
}

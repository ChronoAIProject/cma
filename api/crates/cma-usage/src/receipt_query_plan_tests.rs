use super::*;

#[test]
fn measured_receipt_query_preserves_signed_filter_and_newest_position() {
    let zero = receipt_window_query(0).unwrap();
    assert_eq!((zero.point_ms, zero.legacy_second, zero.earliest_start_ms), (0, 0, -900_000));
    let next = receipt_window_query(1_001).unwrap();
    assert_eq!((next.point_ms, next.legacy_second, next.earliest_start_ms), (1_001, 1, -898_999));
    let limit = receipt_window_query(i64::MAX as u64).unwrap();
    assert_eq!(limit.point_ms, i64::MAX);
    assert!(receipt_window_query(i64::MAX as u64 + 1).is_none());

    let history = [1, 2, 1, 4];
    assert_eq!(receipt_history_position(&history, Some(1)), Some(2));
    assert_eq!(receipt_history_position(&history, None), Some(3));
    assert_eq!(receipt_history_position(&history, Some(5)), None);
    assert_eq!(receipt_history_position(&[], None), None);
}

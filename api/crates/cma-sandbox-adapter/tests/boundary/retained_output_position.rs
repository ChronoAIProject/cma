use cma_sandbox_adapter::retained_output_identity::{
    acknowledged_output_progress, retained_output_position_allowed,
};

#[test]
fn retained_output_position_checks_stream_and_cursor() {
    let stream = uuid::Uuid::from_u128(1);
    let different_stream = uuid::Uuid::from_u128((1u128 << 127) | 1);
    for (actual, cursor, previous, expected) in [
        (stream, 7, None, true),
        (stream, 7, Some(6), true),
        (stream, 8, Some(6), false),
        (stream, 6, Some(6), false),
        (different_stream, 7, Some(6), false),
        (stream, 0, None, false),
        (stream, u64::MAX, Some(u64::MAX - 1), true),
        (stream, 1, Some(u64::MAX), false),
    ] {
        assert_eq!(
            retained_output_position_allowed(actual.as_u128(), stream.as_u128(), cursor, previous),
            expected,
        );
    }
}

#[test]
fn retained_output_acknowledgement_never_moves_progress_backwards() {
    assert_eq!(acknowledged_output_progress(3, 3), None);
    assert_eq!(acknowledged_output_progress(3, 2), None);
    assert_eq!(acknowledged_output_progress(3, 8), Some(8));
    assert_eq!(acknowledged_output_progress(3, u64::MAX), Some(u64::MAX));
    assert_eq!(acknowledged_output_progress(u64::MAX, 1), None);
}

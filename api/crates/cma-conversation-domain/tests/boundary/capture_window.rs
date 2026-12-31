use cma_conversation_domain::capture_window::{permits_capture_window, permits_captured_turn};

#[test]
fn capture_bounds_are_inclusive_and_strictly_advance() {
    assert!(permits_capture_window(1, 65, 8, 11, 3));
    assert!(!permits_capture_window(1, 66, 8, 11, 3));
    assert!(!permits_capture_window(1, 65, 8, 12, 3));
    assert!(!permits_capture_window(1, 2, 8, 8, 3));
    assert!(!permits_capture_window(1, 2, 8, 7, 3));
    assert!(!permits_capture_window(u64::MAX, 0, 8, 9, 3));
    assert!(permits_captured_turn(4, 8, Some(4)));
    assert!(!permits_captured_turn(5, 8, Some(4)));
    assert!(permits_captured_turn(8, 8, None));
    assert!(!permits_captured_turn(0, 8, None));
    assert!(!permits_captured_turn(9, 8, None));
}

#[test]
fn captured_batches_require_every_original_row() {
    use cma_conversation_domain::capture_window::{captured_row_matches, permits_captured_batch};
    assert!(permits_captured_batch(5, 6, 7, 7, 0, 2048));
    assert!(permits_captured_batch(5, 69, 7, 2055, 2048, 2048));
    assert!(!permits_captured_batch(5, 70, 7, 2055, 2048, 2048));
    assert!(!permits_captured_batch(5, 6, 7, 2056, 2049, 2048));
    assert!(!permits_captured_batch(5, 6, 7, 9, 1, 2048));
    assert!(!permits_captured_batch(5, 6, u64::MAX, 0, 1, 2048));

    assert!(captured_row_matches("agent", "agent", 8, 0, 9, "stamp"));
    assert!(captured_row_matches(
        "agent",
        "agent",
        u64::MAX - 1,
        0,
        u64::MAX,
        "stamp"
    ));
    assert!(!captured_row_matches("agent", "agent", 8, 0, 8, "stamp"));
    assert!(!captured_row_matches("agent", "agent", 8, 0, 10, "stamp"));
    assert!(!captured_row_matches("agent", "Agent", 8, 0, 9, "stamp"));
    assert!(!captured_row_matches("agent", "agent", 8, 0, 9, ""));
}

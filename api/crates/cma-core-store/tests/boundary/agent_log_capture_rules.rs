use cma_core_store::agent_log_segments::{
    active_proof::rules::certificate_header_is_valid, capture_point_rules::permits_point_sequences,
};

#[test]
fn captured_points_obey_original_bounds_and_order() {
    let points: Vec<_> = (1_u64..=33).collect();
    assert!(permits_point_sequences(&points[..32], 32));
    assert!(permits_point_sequences(&[1, 9], 9));
    assert!(!permits_point_sequences(&points, 33));
    assert!(!permits_point_sequences(&[], 9));
    assert!(!permits_point_sequences(&[0], 9));
    assert!(!permits_point_sequences(&[1, 1], 9));
    assert!(!permits_point_sequences(&[9, 1], 9));
    assert!(!permits_point_sequences(&[1, 10], 9));
}

#[test]
fn certificate_header_ties_width_and_revision_to_the_agent() {
    assert!(certificate_header_is_valid(
        "agent", "agent", 1, true, 64, 2, 1
    ));
    assert!(!certificate_header_is_valid(
        "agent", "other", 1, true, 64, 2, 1
    ));
    assert!(!certificate_header_is_valid(
        "agent", "agent", 2, true, 64, 2, 1
    ));
    assert!(!certificate_header_is_valid(
        "agent", "agent", 1, false, 64, 2, 1
    ));
    assert!(!certificate_header_is_valid(
        "agent", "agent", 1, true, 63, 2, 1
    ));
    assert!(!certificate_header_is_valid(
        "agent", "agent", 1, true, 64, 2, 0
    ));
}

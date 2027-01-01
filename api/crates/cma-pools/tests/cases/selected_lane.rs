use cma_pools::{
    lane_activation_write_matched, plan_lane_activation_selection, selected_lane_filter,
    warm_pool::WarmPoolLane, LaneActivationSelection, SelectedLaneKey,
};
use mongodb::bson::doc;

#[test]
fn activation_uses_the_exact_selection_and_zero_operator_size() {
    use LaneActivationSelection::*;
    for (selected, operator, replicas, result) in [
        (Some(true), None, 3, Selected),
        (Some(true), Some(2), 2, Selected),
        (Some(false), Some(0), 0, DisabledOutsideSelection),
        (Some(false), Some(0), 1, Refused),
        (Some(false), Some(1), 0, Refused),
        (Some(false), None, 0, Refused),
        (None, Some(0), 0, Refused),
    ] {
        assert_eq!(
            plan_lane_activation_selection(selected, operator, replicas),
            result
        );
    }
}

#[test]
fn activation_accepts_only_a_nonzero_match() {
    assert!(!lane_activation_write_matched(0));
    assert!(lane_activation_write_matched(1));
    assert!(lane_activation_write_matched(2));
    assert!(lane_activation_write_matched(u64::MAX));
}

#[test]
fn selection_filter_preserves_the_entire_captured_lane_identity() {
    let filter = selected_lane_filter(SelectedLaneKey {
        lane: WarmPoolLane::Machine,
        release_seq: i64::MAX,
        pool_id: "selected-machine",
        image: "example.invalid/runtime:released",
    });
    let expected = doc! {
        "_id": "machine",
        "release_seq": i64::MAX,
        "active_default_pool_id": "selected-machine",
        "active_image": "example.invalid/runtime:released",
    };
    assert_eq!(filter.to_vec().unwrap(), expected.to_vec().unwrap());
}

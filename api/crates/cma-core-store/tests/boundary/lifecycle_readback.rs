use cma_core_store::lifecycle_transaction::readback_rules::{
    recorded_effect_confirmed, segmented_change, SegmentedChangeRoute,
};

#[test]
fn only_an_equal_row_confirms_an_effect() {
    assert!(recorded_effect_confirmed(Some(true)));
    assert!(!recorded_effect_confirmed(Some(false)));
    assert!(!recorded_effect_confirmed(None));
}

#[test]
fn only_a_stored_segmented_agent_publishes() {
    assert_eq!(segmented_change(None), SegmentedChangeRoute::Missing);
    assert_eq!(
        segmented_change(Some(false)),
        SegmentedChangeRoute::Complete
    );
    assert_eq!(segmented_change(Some(true)), SegmentedChangeRoute::Publish);
}

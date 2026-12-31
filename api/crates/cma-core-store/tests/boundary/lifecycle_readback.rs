use cma_core_store::lifecycle_transaction::readback_rules::{
    commit_readback_time, first_match, first_publication, next_receipt_effect,
    recorded_effect_confirmed, recorded_row_confirmed, segmented_change, ReceiptCounts,
    ReceiptEffect, SegmentedChangeRoute, UntimedCommit,
};

#[test]
fn only_an_equal_row_confirms_an_effect() {
    assert!(recorded_effect_confirmed(Some(true)));
    assert!(!recorded_effect_confirmed(Some(false)));
    assert!(!recorded_effect_confirmed(None));

    assert!(recorded_row_confirmed(Some(1), 1, |l, r| l == r));
    assert!(!recorded_row_confirmed(Some(2), 1, |l, r| l == r));
    assert!(!recorded_row_confirmed(None, 1, |_, _| true));
}

#[test]
fn an_unknown_commit_is_read_at_its_own_time() {
    assert_eq!(commit_readback_time(Some(7)), Ok(7));
    assert_eq!(commit_readback_time(None::<u64>), Err(UntimedCommit));
}

#[test]
fn a_receipt_is_compared_in_one_order() {
    for bits in 0..81 {
        let counts = ReceiptCounts {
            segments: bits % 3,
            agents: bits / 3 % 3,
            logs: bits / 9 % 3,
            events: bits / 27,
        };
        let mut expected = vec![ReceiptEffect::Sandbox, ReceiptEffect::Children];
        expected.extend((0..counts.segments).map(ReceiptEffect::Segment));
        expected.extend((0..counts.agents).map(ReceiptEffect::Agent));
        expected.extend((0..counts.logs).map(ReceiptEffect::Log));
        expected.extend((0..counts.events).map(ReceiptEffect::Event));
        let compared: Vec<_> = std::iter::successors(Some(ReceiptEffect::Sandbox), |done| {
            next_receipt_effect(counts, *done)
        })
        .collect();
        assert_eq!(compared, expected, "{counts:?}");
    }
}

#[test]
fn the_first_named_record_is_taken() {
    let same = |l: &i32, r: &i32| l == r;
    assert_eq!(first_match(&[4, 5, 5], &5, same), Some(1));
    assert_eq!(first_match(&[4, 5, 5], &6, same), None);
    assert_eq!(first_match(&[], &6, same), None);
}

#[test]
fn only_a_stored_segmented_agent_publishes() {
    for stored in [None, Some(("row", false)), Some(("row", true))] {
        assert_eq!(
            segmented_change(None::<&str>, stored),
            SegmentedChangeRoute::Missing
        );
    }
    for (stored, route) in [
        (None, SegmentedChangeRoute::Missing),
        (Some(("row", false)), SegmentedChangeRoute::Complete),
        (
            Some(("row", true)),
            SegmentedChangeRoute::Publish("agent", "row"),
        ),
    ] {
        assert_eq!(segmented_change(Some("agent"), stored), route);
    }
    assert!(first_publication(None::<&str>));
    assert!(!first_publication(Some("receipt")));
}

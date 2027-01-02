use cma_operation_runner::fenced_timeout::turn_record_rules::*;
use std::cell::Cell;

#[test]
fn receipt_preserves_every_observation_and_complete_record() {
    let admitted = ("original", "agent", 8, 4);
    let another = ("different", "agent", 8, 4);
    let observed = |record, time, order, cursor| ReceiptReadback {
        record,
        admitted: time,
        order,
        cursor,
    };
    let compare = |record, time, order, cursor| {
        same_turn_receipt(
            observed(&admitted, "at", 8, 4),
            observed(record, time, order, cursor),
            |left, right| left == right,
        )
    };
    assert!(compare(&admitted, "at", 8, 4));
    assert!(!compare(&another, "at", 8, 4));
    for (time, order, cursor) in [("later", 8, 4), ("at", 9, 4), ("at", 8, 5)] {
        assert!(!same_turn_receipt(
            observed(&admitted, "at", 8, 4),
            observed(&admitted, time, order, cursor),
            |_, _| panic!("compared a receipt with different coordinates"),
        ));
    }
}

#[test]
fn command_preserves_the_lease_edit_and_work() {
    let original = (("holder", 8, "expires"), Some("edit"), 3, "queued");
    let read = |record, key, revision, target| CommandReadback {
        record,
        key,
        revision,
        target,
    };
    let calls = Cell::new(0);
    let same = |other, key, revision, target| {
        same_turn_command(
            read(&original, "key", 3, Some(7)),
            read(other, key, revision, target),
            |left, right| {
                calls.set(calls.get() + 1);
                left == right
            },
        )
    };
    assert!(same(&original, "key", 3, Some(7)));
    let changes = [
        (("holder", 9, "expires"), Some("edit"), 3, "queued"),
        (("holder", 8, "later"), Some("edit"), 3, "queued"),
        (("holder", 8, "expires"), None, 3, "queued"),
        (("holder", 8, "expires"), Some("edit"), 4, "queued"),
        (("holder", 8, "expires"), Some("edit"), 3, "claimed"),
    ];
    for changed in &changes {
        assert!(!same(changed, "key", 3, Some(7)));
    }
    assert_eq!(calls.get(), 6);
    assert!(!same(&original, "other", 3, Some(7)));
    assert!(!same(&original, "key", 4, Some(7)));
    assert!(!same(&original, "key", 3, None));
    assert!(!same(&original, "key", 3, Some(8)));
    assert_eq!(calls.get(), 6);
}

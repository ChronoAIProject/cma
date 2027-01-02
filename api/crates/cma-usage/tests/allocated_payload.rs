use cma_usage::allocated_payload_rules::{
    billing_uuid_value, payload_bindings, payload_fact_count, payload_fact_order,
    payload_id_inputs, payload_millis, payload_missing_range, payload_sequence,
    PayloadResourceFields,
};
use std::cmp::Ordering;

#[test]
fn keeps_the_billing_wire_limits() {
    assert_eq!(
        payload_millis(9_223_372_036_854_775),
        Some(9_223_372_036_854_775_000)
    );
    assert_eq!(payload_millis(9_223_372_036_854_776), None);
    assert_eq!(payload_millis(u64::MAX), None);
    assert_eq!(
        payload_sequence(i64::MAX as u64 - 1, 10, 10),
        Some(i64::MAX as u64)
    );
    assert_eq!(payload_sequence(i64::MAX as u64, 10, 10), None);
    assert_eq!(payload_sequence(0, 10, 9), None);
    assert_eq!(payload_missing_range(11, 17), Some((11, 17)));
    assert_eq!(payload_missing_range(17, 17), None);
    assert_eq!(payload_missing_range(17, 11), None);

    assert_eq!(payload_fact_count(4, 2), 2);
    assert_eq!(payload_fact_count(2, 4), 2);
    assert_eq!(payload_fact_order(b"a1", b"a2"), Ordering::Less);
    assert_eq!(payload_fact_order(b"a2", b"a1"), Ordering::Greater);
    assert_eq!(payload_fact_order(b"a", b"a1"), Ordering::Less);
    assert_eq!(payload_fact_order(b"a1", b"a1"), Ordering::Equal);
    let sources = payload_id_inputs("stream", "epoch", 3, "transaction", 9);
    assert_eq!(sources.opening, ("stream", "epoch", 3));
    assert_eq!(sources.usage, ("stream", "transaction", 9));

    let incomplete = PayloadResourceFields {
        runtime_id: Some("runtime"),
        runtime_generation: None,
        home_id: Some("home"),
        home_generation: Some("generation"),
    };
    assert!(payload_bindings(true, 1, &incomplete).is_none());
    let stopped = payload_bindings(false, 1, &incomplete).unwrap();
    assert_eq!(stopped.runtime, None);
    assert_eq!(stopped.home, Some(("home", "generation")));
    let unknown_home = PayloadResourceFields {
        home_generation: None,
        ..incomplete
    };
    assert!(payload_bindings(false, 1, &unknown_home).is_none());
    assert_eq!(
        payload_bindings(false, 0, &unknown_home).unwrap().home,
        None
    );

    assert_eq!(billing_uuid_value(0), 0x00000000000040008000000000000000);
    assert_eq!(
        billing_uuid_value(u128::MAX),
        0xffffffffffff4fffbfffffffffffffff
    );
}

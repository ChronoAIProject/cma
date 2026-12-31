use cma_operation_runner::agent_ownership::receiver_binding::{
    confirm_receiver_binding, receiver_acknowledgement_index, receiver_binding,
    receiver_confirmation_prefix_complete, receiver_identity_prefix, receiver_name_coverage,
    receiver_registry_present,
};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Mutex,
};

#[test]
fn receiver_binding_preserves_registry_order_and_acknowledgements() {
    let receivers = Mutex::new(BTreeMap::new());
    let confirmed = Mutex::new(BTreeSet::new());
    assert_eq!(receiver_binding(&receivers, &confirmed), None);
    *receivers.lock().unwrap() = BTreeMap::from([("é".into(), ()), ("a".into(), ())]);
    let framed = [
        0, 0, 0, 0, 0, 0, 0, 1, b'a', 0, 0, 0, 0, 0, 0, 0, 2, 0xc3, 0xa9,
    ];
    let expected: [u8; 32] = Sha256::digest(framed).into();
    assert_eq!(
        receiver_binding(&receivers, &confirmed),
        Some((expected, false))
    );

    for (identity, live) in [("other", true), ("é", false)] {
        confirm_receiver_binding(&receivers, &confirmed, identity, || {
            assert!(receivers.try_lock().is_err());
            assert!(confirmed.try_lock().is_ok());
            live
        });
    }
    assert!(confirmed.lock().unwrap().is_empty());
    confirm_receiver_binding(&receivers, &confirmed, "é", || true);
    assert_eq!(
        receiver_binding(&receivers, &confirmed),
        Some((expected, false))
    );
    confirm_receiver_binding(&receivers, &confirmed, "a", || true);
    assert_eq!(
        receiver_binding(&receivers, &confirmed),
        Some((expected, true))
    );
    assert!(!receiver_confirmation_prefix_complete(1, 2));
    assert!(receiver_confirmation_prefix_complete(2, 2));
    assert!(!receiver_confirmation_prefix_complete(3, 2));

    let names = ["a", "b", "é"];
    assert!(!receiver_registry_present(&[]));
    assert!(receiver_registry_present(&names));
    assert_eq!(receiver_acknowledgement_index("b", &["a", "b", "b"]), Some(1));
    assert_eq!(receiver_acknowledgement_index("b", &["a", "bb", "é"]), None);
    assert!(!receiver_name_coverage(&names, &["a", "bb", "é"]));
    assert!(receiver_name_coverage(&names, &["a", "b", "bb", "é"]));
    receivers.lock().unwrap().insert("b".into(), ());
    confirmed.lock().unwrap().insert("bb".into());
    let missing_middle = receiver_binding(&receivers, &confirmed).unwrap();
    assert!(!missing_middle.1);
    confirm_receiver_binding(&receivers, &confirmed, "b", || true);
    assert_eq!(receiver_binding(&receivers, &confirmed), Some((missing_middle.0, true)));
}

#[test]
fn receiver_identity_prefix_uses_eight_big_endian_bytes() {
    assert_eq!(receiver_identity_prefix(0), [0; 8]);
    assert_eq!(
        receiver_identity_prefix(0x0102_0304_0506_0708),
        [1, 2, 3, 4, 5, 6, 7, 8]
    );
    assert_eq!(receiver_identity_prefix(u64::MAX), [255; 8]);
}

use std::sync::{
    atomic::{AtomicBool, Ordering},
    Mutex,
};

use cma_conversation_service::prepared_wake::{hand_over, pickup, PreparedPickup};

#[test]
fn refused_handoff_returns_the_same_receipt() {
    let held = Mutex::new(Vec::new());
    for sequence in 0..1024 {
        hand_over(&held, (sequence, format!("receipt-{sequence}"))).unwrap();
    }
    let refused = (1024, "original refused receipt".to_owned());
    assert_eq!(
        hand_over(&held, refused).unwrap_err().as_ref(),
        &(1024, "original refused receipt".to_owned())
    );
    let retained = held.into_inner().unwrap();
    assert_eq!(retained.len(), 1024);
    assert_eq!(retained.last(), Some(&(1023, "receipt-1023".to_owned())));
}

#[test]
fn pickup_releases_the_lock_before_reroute_and_takes_cutover_last() {
    let held = Mutex::new(vec![
        (3, "first owned"),
        (4, "first remote"),
        (3, "second owned"),
        (5, "second remote"),
    ]);
    let cutover = AtomicBool::new(false);
    let mut routes = Vec::new();
    let owned = pickup(
        &held,
        &cutover,
        &[3],
        |wake| wake.0,
        |wake| {
            routes.push(wake);
            assert!(held.try_lock().is_ok());
            hand_over(&held, wake).unwrap();
            cutover.store(true, Ordering::Release);
        },
    );
    assert_eq!(
        owned.consumptions,
        [(3, "first owned"), (3, "second owned")]
    );
    assert_eq!(routes, [(4, "first remote"), (5, "second remote")]);
    assert!(owned.cutover);
    let next = pickup(
        &held,
        &cutover,
        &[4, 5],
        |wake| wake.0,
        |_| {
            panic!("both returned receipts now belong to this pass");
        },
    );
    assert_eq!(
        next.consumptions,
        [(4, "first remote"), (5, "second remote")]
    );
    assert!(!next.cutover);
    assert_eq!(
        pickup(&held, &cutover, &[3], |wake| wake.0, |_| {}),
        PreparedPickup::default()
    );
}

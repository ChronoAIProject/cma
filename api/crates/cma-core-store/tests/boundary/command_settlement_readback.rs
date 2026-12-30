use std::cell::RefCell;

use cma_core_store::command_settlement_readback::{
    fetch_in_order,
    rules::{settled_readback_matches, CausalSession, PrimaryMajorityRead},
};
use mongodb::bson::doc;

#[test]
fn majority_readback_requires_exact_receipt_dispatch_and_terminal_status() {
    assert!(settled_readback_matches(true, 7, 7, true, true));
    assert!(settled_readback_matches(true, 8, 7, true, true));
    assert!(!settled_readback_matches(false, 7, 7, true, true));
    assert!(!settled_readback_matches(true, 6, 7, true, true));
    assert!(!settled_readback_matches(true, 7, 7, false, true));
    assert!(!settled_readback_matches(true, 7, 7, true, false));
}

#[tokio::test]
async fn starts_causal_session_before_reading_the_same_command() {
    let observed = RefCell::new(Vec::new());
    let row = fetch_in_order(
        "cmd_recorded",
        async |CausalSession| {
            observed.borrow_mut().push("causal");
            Ok::<_, &'static str>(42u64)
        },
        async |session, PrimaryMajorityRead { command_id }| {
            observed.borrow_mut().push("majority");
            assert_eq!(session, 42);
            assert_eq!(command_id, "cmd_recorded");
            Ok(Some(doc! {"_id":command_id}))
        },
    )
    .await
    .unwrap();
    assert_eq!(row, Some(doc! {"_id":"cmd_recorded"}));
    assert_eq!(observed.into_inner(), ["causal", "majority"]);

    let refused = fetch_in_order(
        "cmd_recorded",
        async |CausalSession| Err::<u64, _>("session unavailable"),
        async |_, _| panic!("read attempted without a session"),
    )
    .await;
    assert_eq!(refused, Err("session unavailable"));
}

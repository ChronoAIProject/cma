#[path = "../src/retirement_activation.rs"]
pub mod retirement_activation;

#[test]
fn exclusion_can_move_with_detached_storage_work() {
    fn assert_send<T: Send>() {}
    assert_send::<retirement_activation::ValidatedLedgerExclusion>();
}

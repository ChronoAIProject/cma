use cma_sandbox_ops::outbox_settlement_rules::*;

#[test]
fn debt_envelope_rule() {
    assert!(debt_envelope("key", "key", "key", 7, 7, 0));
    assert!(!debt_envelope("key", "other", "key", 7, 7, 0));
    assert!(!debt_envelope("key", "key", "key", 7, 8, 0));
    assert!(!debt_envelope("key", "key", "key", 7, 7, -1));
}
#[test]
fn debt_origin_lineage_rule() {
    assert!(debt_origin_lineage(true, true, 7, 8));
    assert!(debt_origin_lineage(false, false, 8, 8));
    assert!(!debt_origin_lineage(true, false, 7, 8));
    assert!(!debt_origin_lineage(true, true, 0, 8));
}
#[test]
fn sealed_credential_roster_rule() {
    assert!(sealed_credential_roster(true, true, 2, 2, true));
    assert!(!sealed_credential_roster(true, true, 2, 3, true));
    assert!(!sealed_credential_roster(true, true, 0, 0, true));
    assert!(!sealed_credential_roster(true, true, 2, 2, false));
}
#[test]
fn sealed_credential_entry_rule() {
    assert!(sealed_credential_entry(true, Some(5), true, true));
    assert!(sealed_credential_entry(true, None, false, false));
    assert!(!sealed_credential_entry(true, Some(5), false, false));
    assert!(!sealed_credential_entry(true, Some(0), true, true));
}
#[test]
fn prepared_home_released_rule() {
    assert!(prepared_home_released(true, Some(true)));
    assert!(prepared_home_released(true, None));
    assert!(!prepared_home_released(true, Some(false)));
    assert!(!prepared_home_released(false, Some(true)));
}
#[test]
fn slot_release_lineage_rule() {
    assert!(slot_release_lineage(false, 7, 8, 9));
    assert!(slot_release_lineage(true, 8, 8, 9));
    assert!(!slot_release_lineage(false, 8, 8, 9));
    assert!(!slot_release_lineage(true, 8, 8, 7));
}
#[test]
fn migrated_mint_payable_rule() {
    assert!(migrated_mint_payable(true, 0, false));
    assert!(!migrated_mint_payable(true, 1, false));
    assert!(!migrated_mint_payable(true, 0, true));
}
#[test]
fn retirement_reservation_fence_rule() {
    assert!(retirement_reservation_fence(2, 4, 2));
    assert!(retirement_reservation_fence(2, 4, 3));
    assert!(!retirement_reservation_fence(2, 4, 4));
    assert!(!retirement_reservation_fence(2, 4, 1));
}
#[test]
fn failed_home_dispatch_rule() {
    assert!(failed_home_dispatch(true, true, true, true, true));
    assert!(!failed_home_dispatch(true, true, true, true, false));
    assert!(!failed_home_dispatch(true, true, true, false, true));
}

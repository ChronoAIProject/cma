use cma_sandbox_ops::outbox_settlement_rules::*;
use vstd::prelude::*;

verus! {
pub fn check_debt_envelope_rule() {
    let valid = debt_envelope("key", "key", "key", 7, 7, 0);
    assert(valid);
    let conflicting = debt_envelope("key", "other", "key", 7, 7, 0);
    assert(!conflicting); // checks debt_envelope_rule with outbox_settlement_client::check_debt_envelope_rule in outbox_settlement::debt_envelope_rule
}
pub fn check_debt_origin_lineage_rule() {
    let valid = debt_origin_lineage(true, true, 7, 8);
    assert(valid);
    let zero = debt_origin_lineage(true, true, 0, 8);
    assert(!zero); // checks debt_origin_lineage_rule with outbox_settlement_client::check_debt_origin_lineage_rule in outbox_settlement::debt_origin_lineage_rule
}
pub fn check_sealed_credential_roster_rule() {
    let valid = sealed_credential_roster(true, true, 2, 2, true);
    assert(valid);
    let duplicate = sealed_credential_roster(true, true, 2, 3, true);
    assert(!duplicate); // checks sealed_credential_roster_rule with outbox_settlement_client::check_sealed_credential_roster_rule in outbox_settlement::sealed_credential_roster_rule
}
pub fn check_sealed_credential_entry_rule() {
    let valid = sealed_credential_entry(true, Some(5), true, true);
    assert(valid);
    let incomplete = sealed_credential_entry(true, Some(5), false, false);
    assert(!incomplete); // checks sealed_credential_entry_rule with outbox_settlement_client::check_sealed_credential_entry_rule in outbox_settlement::sealed_credential_entry_rule
}
pub fn check_prepared_home_released_rule() {
    let completed = prepared_home_released(true, Some(true));
    assert(completed);
    let pending = prepared_home_released(true, Some(false));
    assert(!pending); // checks prepared_home_released_rule with outbox_settlement_client::check_prepared_home_released_rule in outbox_settlement::prepared_home_released_rule
}
pub fn check_slot_release_lineage_rule(same: bool, released: u64, admitted: u64, current: u64) {
    let result = slot_release_lineage(same, released, admitted, current);
    assert(result ==> admitted <= current);
    let prior = slot_release_lineage(false, 7, 8, 9);
    assert(prior);
    let foreign = slot_release_lineage(false, 8, 8, 9);
    assert(!foreign); // checks slot_release_lineage_rule with outbox_settlement_client::check_slot_release_lineage_rule in outbox_settlement::slot_release_lineage_rule
}
pub fn check_migrated_mint_payable_rule() {
    let payable = migrated_mint_payable(true, 0, false);
    assert(payable);
    let additional_key = migrated_mint_payable(true, 1, false);
    assert(!additional_key); // checks migrated_mint_payable_rule with outbox_settlement_client::check_migrated_mint_payable_rule in outbox_settlement::migrated_mint_payable_rule
}
pub fn check_retirement_reservation_fence_rule() {
    let within = retirement_reservation_fence(2, 4, 2);
    assert(within);
    let current = retirement_reservation_fence(2, 4, 4);
    assert(!current); // checks retirement_reservation_fence_rule with outbox_settlement_client::check_retirement_reservation_fence_rule in outbox_settlement::retirement_reservation_fence_rule
}
pub fn check_failed_home_dispatch_rule() {
    let captured = failed_home_dispatch(true, true, true, true, true);
    assert(captured);
    let incomplete = failed_home_dispatch(true, true, true, true, false);
    assert(!incomplete); // checks failed_home_dispatch_rule with outbox_settlement_client::check_failed_home_dispatch_rule in outbox_settlement::failed_home_dispatch_rule
}
}

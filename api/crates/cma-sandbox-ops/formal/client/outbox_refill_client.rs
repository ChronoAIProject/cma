use cma_sandbox_ops::outbox_refill_rules::*;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_refill_scope_rule() {
    let empty = refill_scope(&[], 2);
    assert(!empty); // checks refill_scope_rule with outbox_refill_client::check_refill_scope_rule in outbox_refill_recovery::refill_scope_and_budget_keep_exact_edges
    let allowed = refill_scope(&[7], 2);
    assert(allowed);
}

pub fn check_refill_creator_uuid_rule(identity: &str) {
    let valid = refill_creator_uuid(identity);
    let ghost bytes = identity.spec_bytes();
    assert(bytes.len() == 36 || !valid); // checks refill_creator_uuid_rule with outbox_refill_client::check_refill_creator_uuid_rule in outbox_refill_recovery::refill_creator_accepts_only_the_original_uuid_spelling
}

pub fn check_refill_departure_rule() {
    let unknown = refill_departure(None);
    assert(!unknown); // checks refill_departure_rule with outbox_refill_client::check_refill_departure_rule in outbox_refill_recovery::refill_scope_and_budget_keep_exact_edges
    let current = refill_departure(Some(false));
    assert(!current);
    let expired = refill_departure(Some(true));
    assert(expired);
}

pub fn check_refill_claim_source_rule(key: String) {
    let accepted = refill_claim_source(Some(7u8), RefillPayload::PoolClaim { prepared: false, claim_key: key });
    assert(accepted is Some); // checks refill_claim_source_rule with outbox_refill_client::check_refill_claim_source_rule in outbox_refill_recovery::refill_pool_claim_keeps_its_original_origin_and_payload
    let other = refill_claim_source(Some(7u8), RefillPayload::Other);
    assert(other is None);
}

pub fn check_refill_prepared_creator_rule() {
    let missing = refill_prepared_creator(None, true);
    assert(!missing); // checks refill_prepared_creator_rule with outbox_refill_client::check_refill_prepared_creator_rule in outbox_refill_recovery::refill_pool_claim_keeps_its_original_origin_and_payload
    let prepared = refill_prepared_creator(Some("member"), true);
    assert(prepared);
}

pub fn check_refill_after_activation_rule() {
    let last = refill_after_activation(1);
    assert(last is None); // checks refill_after_activation_rule with outbox_refill_client::check_refill_after_activation_rule in outbox_refill_recovery::refill_scope_and_budget_keep_exact_edges
    let another = refill_after_activation(3);
    assert(another == Some(2u16));
}

}

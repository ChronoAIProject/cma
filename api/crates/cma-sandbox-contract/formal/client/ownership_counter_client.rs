use cma_sandbox_contract::owner_protocol::{
    decision_rules::{begin_negotiation, end_negotiation},
    ownership_settlement_class, OwnershipFailure, OwnershipFailureReason, OwnershipPhase,
};
use cma_sandbox_contract::receiver_settlement::ReceiverSettlementFailure;
use vstd::prelude::*;

verus! {

pub fn check_begin_negotiation() {
    let first = begin_negotiation(false, 0);
    let overlap = begin_negotiation(false, 8);
    let exhausted = begin_negotiation(true, usize::MAX);
    assert(first == (false, Some(1)) && overlap == (true, Some(9)) && exhausted == (true, None)); // checks begin_negotiation_rule with ownership_counter_client::check_begin_negotiation in boundary::authority::negotiation_count_keeps_the_original_boundaries
}

pub fn check_end_negotiation() {
    let final_slot = end_negotiation(1);
    let missing = end_negotiation(0);
    let shared = end_negotiation(8);
    assert(final_slot == Some(0) && missing.is_none() && shared == Some(7)); // checks end_negotiation_rule with ownership_counter_client::check_end_negotiation in boundary::authority::negotiation_count_keeps_the_original_boundaries
}

pub fn check_ownership_settlement_origin() {
    let original = OwnershipFailure::new(OwnershipPhase::Renew, OwnershipFailureReason::Deadline);
    let observed = ownership_settlement_class(original, Some(ReceiverSettlementFailure::Invalid));
    let untyped = ownership_settlement_class(original, None);
    assert(observed is Invalid && untyped is Deadline); // checks ownership_settlement_class_rule with ownership_counter_client::check_ownership_settlement_origin in boundary::authority::explicit_settlement_evidence_wins_over_the_failure_category
}

}

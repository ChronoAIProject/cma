use cma_sandbox_contract::owner_protocol::{
    authority_rules::{covered_pause_generation, current_header_route, inspection_refusal_reportable, staged_inspection_matches, HeaderRoute},
    OwnershipFailureReason,
};
use vstd::prelude::*;

verus! {

pub fn check_covered_pause_generation() {
    let exact = covered_pause_generation(7, Some(7));
    let older = covered_pause_generation(7, Some(6));
    let invalid = covered_pause_generation(0, Some(7));
    let absent = covered_pause_generation(7, None);
    assert(exact == Some(7) && older.is_none() && invalid.is_none() && absent.is_none()); // checks covered_pause_generation_rule with transport_authority_client::check_covered_pause_generation in owner_protocol::authority::tests::default_pause_lookup_keeps_original_priority
}

pub fn check_inspection_refusal_reportable() {
    let seen = inspection_refusal_reportable(OwnershipFailureReason::Deadline);
    let lost = inspection_refusal_reportable(OwnershipFailureReason::AuthorityLost);
    assert(seen && !lost); // checks inspection_refusal_reportable_rule with transport_authority_client::check_inspection_refusal_reportable in owner_protocol::authority::tests::inspection_scope_keeps_binding_expiry_and_refusal
}

pub fn check_staged_inspection_matches() {
    let current = staged_inspection_matches("runtime", "runtime", true);
    let foreign = staged_inspection_matches("other", "runtime", true);
    let expired = staged_inspection_matches("runtime", "runtime", false);
    assert(current && !foreign && !expired); // checks staged_inspection_matches_rule with transport_authority_client::check_staged_inspection_matches in owner_protocol::authority::tests::inspection_scope_keeps_binding_expiry_and_refusal
}

pub fn check_current_header_route() {
    let absent = current_header_route(None);
    let revoked = current_header_route(Some(false));
    let current = current_header_route(Some(true));
    assert(absent is Absent && revoked is Revoked && current is Current); // checks current_header_route_rule with transport_authority_client::check_current_header_route in owner_protocol::authority::tests::default_settlement_and_scope_preserve_custody
}

}

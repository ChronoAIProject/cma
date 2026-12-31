use cma_sandbox_ops::outbox_payable_mint_rules::*;
use cma_types::{CompensationDebtKind, OutboxStatus};
use vstd::prelude::*;

verus! {

pub fn check_payable_request_rule(operation: &str, provider: &str, digest: &str) {
    let approved = payable_request(PayableRequest::Mint(MintCoordinates { operation, provider, digest }));
    assert(approved == Some(MintCoordinates { operation, provider, digest })); // checks payable_request_rule with outbox_payable_mint_client::check_payable_request_rule in outbox_payable_mint::payable_mint_preserves_read_order_and_refusals
    let key = payable_request(PayableRequest::Key);
    assert(key is None);
}

pub fn check_payable_kind_rule() {
    let wrong = payable_kind(CompensationDebtKind::ChannelUnbind);
    assert(!wrong); // checks payable_kind_rule with outbox_payable_mint_client::check_payable_kind_rule in outbox_payable_mint::payable_mint_preserves_read_order_and_refusals
    let credential = payable_kind(CompensationDebtKind::CredentialRevoke);
    assert(credential);
}

pub fn check_payable_scope_field_rule(stored: &str, expected: &str) {
    let matched = payable_scope_field(stored, expected);
    assert(matched == (stored@ == expected@)); // checks payable_scope_field_rule with outbox_payable_mint_client::check_payable_scope_field_rule in outbox_payable_mint::payable_mint_preserves_read_order_and_refusals
}

pub fn check_payable_reference_origin_rule(foreign: &str, accepted: &str)
    requires foreign@ != accepted@,
{
    let retirement = ReferenceOrigin { resource: ReferenceResource::Agent("agent"), op_id: accepted, op_fence: 11 };
    let stored = ReferenceOrigin { resource: ReferenceResource::Agent("agent"), op_id: foreign, op_fence: 11 };
    let same_fence_foreign = payable_reference_origin(Some(stored), retirement);
    assert(!same_fence_foreign); // checks payable_reference_origin_rule with outbox_payable_mint_client::check_payable_reference_origin_rule in outbox_payable_mint::payable_reference_keeps_the_original_resource_and_admission
    let child = ReferenceOrigin { resource: ReferenceResource::Workspace("agent"), op_id: foreign, op_fence: 12 };
    let different_counter = payable_reference_origin(Some(child), retirement);
    assert(different_counter);
}

pub fn check_payable_phase_rule() {
    let pending = payable_phase(OutboxStatus::Pending);
    assert(pending is Pending); // checks payable_phase_rule with outbox_payable_mint_client::check_payable_phase_rule in outbox_payable_mint::payable_mint_reads_the_exact_source_guard_before_the_payload
    let dead = payable_phase(OutboxStatus::DeadLetter);
    assert(dead is Refused);
}

pub fn check_payable_payload_rule(stored: MintCoordinates<String>, requested: &MintCoordinates<&str>)
    requires stored.digest@ != requested.digest@,
{
    let mut roster = Vec::new();
    roster.push(Some(stored));
    let named = payable_payload(PayablePayload::Targets(roster), requested);
    assert(!named); // checks payable_payload_rule with outbox_payable_mint_client::check_payable_payload_rule in outbox_payable_mint::payable_targets_match_all_three_coordinates
}

}

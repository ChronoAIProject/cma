use cma_sandbox_ops::outbox_stored_fields_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_stored_outbox_fence() {
    let result = qualify_fence(Some(-1), -1);
    assert(result == Err(FenceRefusal::Invalid)); // checks stored_outbox_fence_rule with outbox_stored_fields_client::check_stored_outbox_fence in outbox_stored_fields::stored_fields_preserve_lease_refusal_order
    let stale = qualify_fence(Some(3), 4);
    assert(stale == Err(FenceRefusal::Stale));
}

pub fn check_stored_admitted_fence() {
    let result = admitted_fence_matches(Some(3), 4, 4);
    assert(!result); // checks stored_admitted_fence_rule with outbox_stored_fields_client::check_stored_admitted_fence in outbox_stored_fields::stored_fields_preserve_lease_refusal_order
    let absent = admitted_fence_matches(None, 4, 4);
    assert(absent);
}

pub fn check_stored_lease_document() {
    let malformed = stored_lease_document::<u8>(LeaseDocument::Malformed);
    assert(malformed == Err(LeaseDocumentRefusal::Invalid)); // checks stored_lease_document_rule with outbox_stored_fields_client::check_stored_lease_document in outbox_stored_fields::stored_fields_preserve_lease_refusal_order
    let absent = stored_lease_document::<u8>(LeaseDocument::Absent);
    assert(absent == Err(LeaseDocumentRefusal::Superseded));
}

pub fn check_stored_origin_field(expected: &str) {
    let missing = stored_origin_field(None, expected);
    assert(!missing); // checks stored_origin_field_rule with outbox_stored_fields_client::check_stored_origin_field in outbox_stored_fields::stored_fields_preserve_lease_refusal_order
    let exact = stored_origin_field(Some(expected), expected);
    assert(exact);
}

pub fn check_stored_outbox_status(text: &str)
    requires text@ != "guard_pending"@, text@ != "pending"@, text@ != "settled"@, text@ != "dead_letter"@,
{
    let malformed = stored_outbox_status(text);
    assert(malformed is None); // checks stored_outbox_status_rule with outbox_stored_fields_client::check_stored_outbox_status in outbox_stored_fields::stored_fields_decode_exact_bson_and_status
}

pub fn check_stored_numeric_field() {
    let wrong = stored_numeric_field(StoredNumeric::Invalid);
    assert(wrong is None); // checks stored_numeric_field_rule with outbox_stored_fields_client::check_stored_numeric_field in outbox_stored_fields::stored_fields_decode_exact_bson_and_status
    let narrow = stored_numeric_field(StoredNumeric::Int32(-7));
    assert(narrow == Some(Some(-7i64)));
}

pub fn check_stored_signed_fence() {
    let overflow = stored_signed_fence(i64::MAX as u64 + 1);
    assert(overflow is None); // checks stored_signed_fence_rule with outbox_stored_fields_client::check_stored_signed_fence in outbox_stored_fields::stored_fields_preserve_lease_refusal_order
}

pub fn check_stored_identity_subset() {
    let missing = stored_identity_subset(&[Some(true), None]);
    assert(!missing); // checks stored_identity_subset_rule with outbox_stored_fields_client::check_stored_identity_subset in outbox_stored_fields::stored_fields_match_the_original_subset
}

pub fn check_stored_due_floor() {
    let result = stored_due_floor(StoredDue::<u8, u8, u8>::Defer(7, 4), 9);
    assert(result == StoredDue::Defer(9, 4u8)); // checks stored_due_floor_rule with outbox_stored_fields_client::check_stored_due_floor in outbox_stored_fields::stored_fields_retain_retry_and_deferral_payload
    let unchanged = stored_due_floor(StoredDue::<u8, u8, u8>::Unchanged(11), 9);
    assert(unchanged == StoredDue::Unchanged(11u8));
}

}

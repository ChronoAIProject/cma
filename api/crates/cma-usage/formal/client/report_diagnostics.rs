use cma_usage::{infrastructure_read, option_binary64_equal};
use vstd::prelude::*;

verus! {

pub fn check_infrastructure_read() {
    let absent = infrastructure_read(None, 100);
    let no_observation = infrastructure_read(Some(None), 100);
    let boundary = infrastructure_read(Some(Some(10)), 100);
    let expired = infrastructure_read(Some(Some(9)), 100);
    let future = infrastructure_read(Some(Some(101)), 100);
    assert(absent is Unavailable);
    assert(no_observation is Stale);
    assert(boundary is Retain); // checks infrastructure_read_rule as diagnostic_infrastructure_read with check_infrastructure_read in diagnostic_observations_keep_the_exact_freshness_boundary
    assert(expired is Stale);
    assert(future is Retain);
}

pub fn check_optional_float_equality() {
    let empty = option_binary64_equal(None, None);
    let one = option_binary64_equal(None, Some(0));
    let zeros = option_binary64_equal(Some(0), Some(0x8000_0000_0000_0000));
    let infinities = option_binary64_equal(Some(0x7ff0_0000_0000_0000), Some(0x7ff0_0000_0000_0000));
    let nans = option_binary64_equal(Some(0x7ff8_0000_0000_0000), Some(0x7ff8_0000_0000_0000));
    let signed = option_binary64_equal(Some(0x3ff0_0000_0000_0000), Some(0xbff0_0000_0000_0000));
    assert(empty);
    assert(!one);
    assert(zeros); // checks option_binary64_equal_rule as diagnostic_optional_float_equality with check_optional_float_equality in diagnostic_optional_fields_follow_numeric_equality
    assert(infinities);
    assert(!nans);
    assert(!signed);
}

}

use cma_usage::{
    diagnostic_assignment_clear, diagnostic_batch_allowed, diagnostic_expiry, diagnostic_revision,
};
use cma_usage::{
    diagnostic_start, same_diagnostic_binding, same_optional_number, same_optional_restart,
    same_optional_text, DiagnosticBinding,
};

verus! {

pub fn check_diagnostic_batch() {
    let empty = diagnostic_batch_allowed(0);
    assert(empty);
    let last = diagnostic_batch_allowed(200);
    assert(last); // checks diagnostic_batch_allowed_rule as diagnostic_batch_allowed with check_diagnostic_batch in diagnostic_page_and_storage_boundaries
    let too_many = diagnostic_batch_allowed(201);
    assert(!too_many);
}

pub fn check_diagnostic_assignment(key: String, other: String) {
    let mut active = Vec::new();
    let before = diagnostic_assignment_clear(active.as_slice(), &key);
    assert(before);
    active.push(other);
    let still_clear = diagnostic_assignment_clear(active.as_slice(), &key);
    assert(still_clear <==> active@[0]@ != key@); // checks diagnostic_assignment_clear_rule as diagnostic_assignment_clear with check_diagnostic_assignment in diagnostic_page_and_storage_boundaries
    active.push(key);
    let assigned = diagnostic_assignment_clear(active.as_slice(), &active[1]);
    assert(!assigned);
}

pub fn check_diagnostic_revision() {
    let zero = diagnostic_revision(0);
    assert(zero == 0);
    let last_positive = diagnostic_revision(i64::MAX as u64);
    assert(last_positive == i64::MAX);
    let first_negative = diagnostic_revision(0x8000_0000_0000_0000);
    assert(first_negative == i64::MIN); // checks diagnostic_revision_rule as diagnostic_revision with check_diagnostic_revision in diagnostic_page_and_storage_boundaries
    let last = diagnostic_revision(u64::MAX);
    assert(last == -1);
}

pub fn check_diagnostic_expiry() {
    let from_zero = diagnostic_expiry(0);
    assert(from_zero.millis == 86_400_000); // checks diagnostic_expiry_rule as diagnostic_expiry with check_diagnostic_expiry in diagnostic_page_and_storage_boundaries
    assert(!from_zero.add_overflow && !from_zero.multiply_overflow);
    let wrapped = diagnostic_expiry(u64::MAX);
    assert(wrapped.add_overflow && wrapped.millis == 86_399_000);
}

pub fn check_diagnostic_optional_identity(first: &String, second: &String) {
    let text = same_optional_text(Some(first), Some(second));
    assert(text <==> first@ == second@); // checks diagnostic_optional_text_equal_rule as diagnostic_optional_text with check_diagnostic_optional_identity in diagnostic_optional_binding_parts_keep_their_presence
    let text_missing = same_optional_text(Some(first), None);
    assert(!text_missing);

    let number = same_optional_number(Some(1), Some(1));
    assert(number); // checks diagnostic_optional_number_equal_rule as diagnostic_optional_number with check_diagnostic_optional_identity in diagnostic_optional_binding_parts_keep_their_presence
    let number_missing = same_optional_number(Some(1), None);
    assert(!number_missing);

    let restart = same_optional_restart(Some(-1_i32), Some(-1_i32));
    assert(restart); // checks diagnostic_optional_restart_equal_rule as diagnostic_optional_restart with check_diagnostic_optional_identity in diagnostic_optional_binding_parts_keep_their_presence
    let restart_missing = same_optional_restart(Some(0), None);
    assert(!restart_missing);
}

pub fn check_exact_diagnostic_identity(old: &DiagnosticBinding<'_>, new: &DiagnosticBinding<'_>) {
    let equivalent = same_diagnostic_binding(old, new);
    assert(equivalent ==> old.owner_subject@ == new.owner_subject@); // checks same_normalized_binding as diagnostic_identity with check_exact_diagnostic_identity in diagnostic_continuity_preserves_only_exact_recent_records
    assert(equivalent ==> old.runtime_generation == new.runtime_generation);
    assert(equivalent ==> old.volume_uid@ == new.volume_uid@);
    assert(equivalent ==> old.revision == new.revision);
    let no_history = diagnostic_start(None, new);
    assert(no_history == new.valid_from); // checks diagnostic_start_rule as diagnostic_start with check_exact_diagnostic_identity in diagnostic_continuity_preserves_only_exact_recent_records
    let back = diagnostic_start(Some(old), new);
    assert(old.owner_subject@ != new.owner_subject@ ==> back == new.valid_from);
}

}

use cma_usage::{diagnostic_key, physical_binding_key};

verus! {

pub fn check_diagnostic_keys() {
    proof {
        reveal_strlit("cluster");
        reveal_strlit("ns");
        reveal_strlit("pod");
        reveal_strlit("pod:");
        reveal_strlit("volume");
        reveal_strlit("pvc");
        reveal_strlit("diagnostic:");
        reveal_strlit("cluster:ns:pod:pod");
        reveal_strlit("cluster:ns:pod:");
        reveal_strlit("cluster:ns:pvc:volume");
        reveal_strlit("diagnostic:cluster:ns:pvc:volume");
    }
    let compute = physical_binding_key("cluster", "ns", true, Some("pod"), "volume", "pvc");
    assert(compute@ =~= "cluster:ns:pod:pod"@); // checks physical_binding_key_rule as diagnostic_physical_key with check_diagnostic_keys in diagnostic_collection_keys_keep_original_names
    let missing = physical_binding_key("cluster", "ns", true, None, "volume", "pvc");
    assert(missing@ =~= "cluster:ns:pod:"@);
    let home = physical_binding_key("cluster", "ns", false, Some("pod"), "volume", "pvc");
    assert(home@ =~= "cluster:ns:pvc:volume"@);
    let key = diagnostic_key("cluster:ns:pvc:volume");
    assert(key@ =~= "diagnostic:cluster:ns:pvc:volume"@); // checks diagnostic_key_rule as diagnostic_document_key with check_diagnostic_keys in diagnostic_collection_keys_keep_original_names
}

}

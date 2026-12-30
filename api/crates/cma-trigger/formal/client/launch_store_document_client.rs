use cma_trigger::launch_store_document_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_stored_event_sequence(sequence: u64) {
    let accepted = event_sequence_positive(sequence);
    assert(accepted ==> sequence >= 1);
    let first = event_sequence_positive(1);
    assert(first); // checks event_sequence_positive_result with check_stored_event_sequence in launch_store_documents_preserve_event_identity_and_bson_shape
    let refused = event_sequence_positive(0);
    assert(!refused);
}

pub fn check_stored_text_field(observed: Option<&str>, expected: &str) {
    let accepted = stored_text_field_matches(observed, expected);
    assert(accepted ==> observed is Some && observed->0@ == expected@);
    let exact = stored_text_field_matches(Some("lch_one"), "lch_one");
    assert(exact); // checks stored_text_field_result with check_stored_text_field in launch_store_documents_preserve_event_identity_and_bson_shape
    assert("lch_other"@ != "lch_one"@) by(compute);
    let refused = stored_text_field_matches(Some("lch_other"), "lch_one");
    assert(!refused);
    let absent = stored_text_field_matches(None, expected);
    assert(!absent);
}

pub fn check_stored_integer_field(observed: Option<i64>, expected: i64) {
    let accepted = stored_integer_field_matches(observed, expected);
    assert(accepted ==> observed == Some(expected));
    let exact = stored_integer_field_matches(Some(10), 10);
    assert(exact); // checks stored_integer_field_result with check_stored_integer_field in launch_store_documents_preserve_event_identity_and_bson_shape
    let refused = stored_integer_field_matches(Some(9), 10);
    assert(!refused);
    let absent = stored_integer_field_matches(None, expected);
    assert(!absent);
}

pub fn check_launch_mutation_version(version: u64) {
    let accepted = launch_mutation_version_positive(version);
    assert(accepted ==> version >= 1);
    let first = launch_mutation_version_positive(1);
    assert(first); // checks launch_mutation_version_result with check_launch_mutation_version in trigger_service_cases::launch_store_documents_require_exact_nullable_fields
    let zero = launch_mutation_version_positive(0);
    assert(!zero);
}

pub fn check_stored_nullable_text(observed: StoredNullable<&str>, expected: Option<&str>) {
    let accepted = stored_nullable_text_matches(observed, expected);
    assert(accepted ==> match observed {
        StoredNullable::Null => expected is None,
        StoredNullable::Value(actual) => expected is Some && actual@ == expected->0@,
        _ => false,
    });
    let null = stored_nullable_text_matches(StoredNullable::Null, None);
    assert(null); // checks stored_nullable_text_result with check_stored_nullable_text in trigger_service_cases::launch_store_documents_require_exact_nullable_fields
    let exact = stored_nullable_text_matches(StoredNullable::Value("worker"), Some("worker"));
    assert(exact);
    assert("other"@ != "worker"@) by(compute);
    let different = stored_nullable_text_matches(StoredNullable::Value("other"), Some("worker"));
    assert(!different);
    let missing = stored_nullable_text_matches(StoredNullable::Missing, None);
    assert(!missing);
    let invalid = stored_nullable_text_matches(StoredNullable::InvalidType, None);
    assert(!invalid);
}

pub fn check_stored_nullable_integer(observed: StoredNullable<i64>, expected: Option<i64>) {
    let accepted = stored_nullable_integer_matches(observed, expected);
    assert(accepted ==> match observed {
        StoredNullable::Null => expected is None,
        StoredNullable::Value(actual) => expected == Some(actual),
        _ => false,
    });
    let exact = stored_nullable_integer_matches(StoredNullable::Value(7), Some(7));
    assert(exact); // checks stored_nullable_integer_result with check_stored_nullable_integer in trigger_service_cases::launch_store_documents_require_exact_nullable_fields
    let different = stored_nullable_integer_matches(StoredNullable::Value(8), Some(7));
    assert(!different);
    let null = stored_nullable_integer_matches(StoredNullable::Null, None);
    assert(null);
    let missing = stored_nullable_integer_matches(StoredNullable::Missing, None);
    assert(!missing);
    let invalid = stored_nullable_integer_matches(StoredNullable::InvalidType, None);
    assert(!invalid);
}

pub fn check_home_capacity_marker() {
    let missing = home_capacity_marker(StoredHomeCapacity::Missing);
    assert(missing == Some(false));
    let present = home_capacity_marker(StoredHomeCapacity::Flag(true));
    assert(present == Some(true));
    let denied = home_capacity_marker(StoredHomeCapacity::Flag(false));
    assert(denied is None); // checks home_capacity_marker_result with check_home_capacity_marker in trigger_service_cases::launch_store_documents_preserve_admission_marker
    let invalid = home_capacity_marker(StoredHomeCapacity::InvalidType);
    assert(invalid is None);
}
}

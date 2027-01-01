use cma_sandbox_adapter::permanent_custody::key_policy::custody_key_admitted;
use cma_sandbox_adapter::permanent_custody::key_policy::*;
use vstd::prelude::*;

verus! {

pub fn check_custody_operation(original: &str, canonical: &str) {
    let admitted = custody_operation_is_canonical(original, canonical);
    let good = "de98646f-1234-4234-8234-0123456789ab";
    let upper = "DE98646F-1234-4234-8234-0123456789AB";
    let nil = "00000000-0000-0000-0000-000000000000";
    let exact = custody_operation_is_canonical(good, good);
    let different = custody_operation_is_canonical(upper, good);
    let zero = custody_operation_is_canonical(nil, nil);
    proof { reveal_strlit("de98646f-1234-4234-8234-0123456789ab");
        reveal_strlit("DE98646F-1234-4234-8234-0123456789AB");
        reveal_strlit("00000000-0000-0000-0000-000000000000"); }
    assert((admitted ==> original@ == canonical@ && original@ != nil@) && exact && !different && !zero); // checks custody_operation_rule with check_custody_operation in permanent_custody::custody_key_preserves_namespace_and_operation
}

pub fn check_custody_key_parts() {
    let valid: &[&str] = &["retirement-v1", "operation", "digest"];
    let extra: &[&str] = &["retirement-v1", "operation", "digest", ""];
    let wrong: &[&str] = &["retirement-v2", "operation", "digest"];
    proof { reveal_strlit("retirement-v1"); reveal_strlit("retirement-v2"); }
    let found = custody_key_parts(valid);
    let extra_component = custody_key_parts(extra);
    let other_namespace = custody_key_parts(wrong);
    assert(found == Some(("operation", "digest")) && extra_component is None && other_namespace is None); // checks custody_key_parts_rule with check_custody_key_parts in permanent_custody::custody_key_preserves_namespace_and_operation
}

pub fn check_custody_key_owner(operation: &str, expected: &str) {
    let admitted = custody_key_owner(operation, expected);
    let exact = custody_key_owner("recorded", "recorded");
    let foreign = custody_key_owner("foreign", "recorded");
    proof { reveal_strlit("recorded"); reveal_strlit("foreign"); }
    assert(admitted == (operation@ == expected@) && exact && !foreign); // checks custody_key_owner_rule with check_custody_key_owner in permanent_custody::custody_key_preserves_namespace_and_operation
}

pub fn check_custody_read_fields() {
    proof { reveal_strlit("hash"); reveal_strlit("other"); }
    let cap = 67_108_864u64;
    let exact = custody_read_fields_allowed("hash", "hash", Some(1), cap);
    let excess = custody_read_fields_allowed("hash", "hash", Some(1), cap + 1);
    let wrong = custody_read_fields_allowed("other", "hash", Some(1), cap);
    let zero = custody_read_fields_allowed("hash", "hash", Some(0), cap);
    let missing = custody_read_fields_allowed("hash", "hash", None, cap);
    assert(exact && !excess && !wrong && !zero && !missing); // checks custody_read_fields_rule with check_custody_read_fields in permanent_custody::custody_read_requires_exact_digest_positive_generation_and_bounded_size
}

pub fn check_custody_key_admission(operation: &str, canonical: &str, content_allowed: bool) {
    proof { reveal_strlit("00000000-0000-0000-0000-000000000000"); }
    let allowed = custody_key_admitted(operation, canonical, content_allowed);
    assert(allowed == (operation@ == canonical@ && canonical@ != "00000000-0000-0000-0000-000000000000"@ && content_allowed)); // checks custody_key_admission_rule with custody_key::check_custody_key_admission in permanent_custody::custody_key_preserves_namespace_and_operation
}

}

use cma_sandbox_adapter::deployment_policy::*;
use vstd::prelude::*;

verus! {
pub fn check_oci_name_byte() {
    let punctuation = oci_name_byte(b'/');
    let at = oci_name_byte(b'@');
    assert(punctuation && !at); // checks oci_name_byte_rule with check_oci_name_byte in deployment_policy::immutable_reference_accepts_only_original_name_and_digest
}
pub fn check_oci_name_edge() {
    let letter = oci_name_edge(b'Z');
    let dot = oci_name_edge(b'.');
    assert(letter && !dot); // checks oci_name_edge_rule with check_oci_name_edge in deployment_policy::immutable_reference_accepts_only_original_name_and_digest
}
pub fn check_oci_digest_byte() {
    let lower = oci_digest_byte(b'f');
    let upper = oci_digest_byte(b'F');
    assert(lower && !upper); // checks oci_digest_byte_rule with check_oci_digest_byte in deployment_policy::immutable_reference_accepts_only_original_name_and_digest
}
pub fn check_oci_reference_valid() {
    let absent = oci_reference_valid(&[], &[]);
    assert(!absent); // checks oci_reference_valid_rule with check_oci_reference_valid in deployment_policy::immutable_reference_accepts_only_original_name_and_digest
}
pub fn check_image_reference() {
    let missing = image_reference(None);
    let malformed = image_reference(Some((&[], &[])));
    assert(missing == ImageReference::MissingDigest && malformed == ImageReference::Invalid); // checks image_reference_rule with check_image_reference in deployment_policy::immutable_reference_accepts_only_original_name_and_digest
}
pub fn check_positive_generation() {
    let first = positive_generation(1);
    let zero = positive_generation(0);
    assert(first && !zero); // checks positive_generation_rule with check_positive_generation in deployment_policy::generation_and_capacity_refuse_any_zero
}
pub fn check_positive_capacity() {
    let positive = positive_capacity(1, 1);
    let missing_cpu = positive_capacity(0, 1);
    let missing_memory = positive_capacity(1, 0);
    assert(positive && !missing_cpu && !missing_memory); // checks positive_capacity_rule with check_positive_capacity in deployment_policy::generation_and_capacity_refuse_any_zero
}
}

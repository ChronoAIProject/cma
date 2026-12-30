use cma_runtime::ledger_descriptor::*;
use cma_runtime_wire::runtime_ledger_maintenance::valid_sha256;
use vstd::prelude::*;

verus! {

pub fn check_sealed_fresh_intent(envelope: u8, version: u8, predecessor: Option<u64>, digest: &str) {
    let accepted = sealed_fresh_intent(envelope, version, predecessor, digest);
    let digest_ok = valid_sha256(digest);
    let ghost refused = envelope != 1 || version != 4 || predecessor.is_some() || !digest_ok;
    assert(accepted == !refused); // checks sealed_fresh_intent_rule with ledger_descriptor_client::check_sealed_fresh_intent in ledger_descriptor::retained_intents_require_exact_bindings
    let present = sealed_fresh_intent(1, 4, Some(3), digest);
    assert(!present);
}

pub fn check_historical_fresh_intent(version: u8) {
    let actual = historical_fresh_intent(version);
    let legacy = historical_fresh_intent(2);
    let live = historical_fresh_intent(4);
    assert(actual == (version == 2) && legacy && !live); // checks historical_fresh_intent_rule with ledger_descriptor_client::check_historical_fresh_intent in ledger_descriptor::retained_intents_require_exact_bindings
}

pub fn check_conversion_intent(version: u8, predecessor: Option<u64>, digest: &str) {
    let actual = conversion_intent(version, predecessor, digest);
    let digest_ok = valid_sha256(digest);
    let ghost refused = version != 1 || predecessor.is_none() || !digest_ok;
    assert(actual == !refused); // checks conversion_intent_rule with ledger_descriptor_client::check_conversion_intent in ledger_descriptor::retained_intents_require_exact_bindings
    let absent = conversion_intent(1, None, digest);
    assert(!absent);
}

pub fn check_descriptor_version(version: u8) {
    let actual = descriptor_version(version);
    let old = descriptor_version(2);
    let live = descriptor_version(4);
    let gap = descriptor_version(3);
    assert(actual == (version == 2 || version == 4) && old && live && !gap); // checks descriptor_version_rule with ledger_descriptor_client::check_descriptor_version in ledger_descriptor::retained_intents_require_exact_bindings
}

pub fn check_descriptor_predecessor(version: u8, born: u64, current: u64, generation: u64, digest: &str) {
    let actual = descriptor_predecessor(version, born, current, generation, digest);
    let digest_ok = valid_sha256(digest);
    let ghost refused = version != 4 || generation < born || generation > current || !digest_ok;
    assert(actual == !refused); // checks descriptor_predecessor_rule with ledger_descriptor_client::check_descriptor_predecessor in ledger_descriptor::retained_intents_require_exact_bindings
    let before_birth = descriptor_predecessor(4, 9, 12, 8, digest);
    assert(!before_birth);
}

pub fn check_intent_encoding(observed: &[u8], encoded: &[u8]) {
    let actual = exact_intent_encoding(observed, encoded);
    let ghost differs = observed.len() != encoded.len()
        || exists |i: int| 0 <= i < observed.len() && i < encoded.len() && #[trigger] observed@[i] != encoded@[i];
    assert(actual == !differs); // checks exact_intent_encoding_rule with ledger_descriptor_client::check_intent_encoding in ledger_descriptor::retained_intents_require_exact_bindings
    let exact = exact_intent_encoding(&[1, 2], &[1, 2]);
    let prefix = exact_intent_encoding(&[1, 2], &[1]);
    assert(exact && !prefix);
}

pub fn check_historical_generation(observed: u64, born: u64) {
    let actual = historical_generation_matches(observed, born);
    let exact = historical_generation_matches(5, 5);
    let newer = historical_generation_matches(6, 5);
    assert(actual == (observed as int - born == 0) && exact && !newer); // checks historical_generation_rule with ledger_descriptor_client::check_historical_generation in ledger_descriptor::sqlite_identity_requires_exact_application_version_and_generation
}

pub fn check_descriptor_application(observed: i64) {
    let actual = descriptor_application_matches(observed);
    let exact = descriptor_application_matches(0x434d4132);
    let different = descriptor_application_matches(0x434d4133);
    assert(actual == (observed == 0x434d4132) && exact && !different); // checks descriptor_application_rule with ledger_descriptor_client::check_descriptor_application in ledger_descriptor::sqlite_identity_requires_exact_application_version_and_generation
}

pub fn check_descriptor_database_version(observed: i64, version: u8) {
    let actual = descriptor_database_version_matches(observed, version);
    let exact = descriptor_database_version_matches(4, 4);
    let wraps = descriptor_database_version_matches(260, 4);
    assert(actual == (observed == version as i64) && exact && !wraps); // checks descriptor_database_version_rule with ledger_descriptor_client::check_descriptor_database_version in ledger_descriptor::sqlite_identity_requires_exact_application_version_and_generation
}

pub fn check_descriptor_generation_floor(observed: u64, born: u64) {
    let actual = descriptor_generation_at_least_birth(observed, born);
    let exact = descriptor_generation_at_least_birth(5, 5);
    let older = descriptor_generation_at_least_birth(4, 5);
    assert(actual == !(observed < born) && exact && !older); // checks descriptor_generation_floor_rule with ledger_descriptor_client::check_descriptor_generation_floor in ledger_descriptor::sqlite_identity_requires_exact_application_version_and_generation
}


pub fn check_descriptor_identity(
    observed: DescriptorIdentity<'_>, expected: DescriptorIdentity<'_>, born: u64, current: u64,
) {
    let ghost mismatch = observed.sandbox@ != expected.sandbox@ || observed.home@ != expected.home@
        || observed.admission@ != expected.admission@ || observed.pages != expected.pages
        || born == 0 || born > current;
    let actual = descriptor_identity_matches(observed, expected, born, current);
    assert(actual == !mismatch); // checks descriptor_identity_rule with ledger_descriptor_client::check_descriptor_identity in ledger_descriptor::descriptor_bindings_require_the_original_identity
}

pub fn check_descriptor_store_spelling(original: &str, rendered: Option<&str>) {
    let actual = descriptor_store_spelling_matches(original, rendered);
    let ghost available = match rendered {
        Some(text) => text@ == original@,
        None => false,
    };
    assert(actual == available); // checks descriptor_store_spelling_rule with ledger_descriptor_client::check_descriptor_store_spelling in ledger_descriptor::descriptor_bindings_require_the_original_identity
    let no_parse = descriptor_store_spelling_matches(original, None);
    assert(!no_parse);
}

pub fn check_descriptor_path(
    observed: &[cma_runtime::filesystem_rules::PathPart<'_>],
    expected: &[cma_runtime::filesystem_rules::PathPart<'_>],
) {
    use cma_runtime::filesystem_rules::{path_part_matches, PathPart};
    let actual = descriptor_path_matches(observed, expected);
    let ghost different = observed.len() != expected.len() || exists |i: int|
        0 <= i < observed.len() && i < expected.len() && !path_part_matches(#[trigger] observed@[i], #[trigger] expected@[i]);
    assert(actual == !different); // checks descriptor_path_rule with ledger_descriptor_client::check_descriptor_path in ledger_descriptor::descriptor_bindings_require_the_original_identity
    let exact = descriptor_path_matches(&[PathPart::Root], &[PathPart::Root]);
    let only_prefix = descriptor_path_matches(&[PathPart::Root], &[PathPart::Root, PathPart::Parent]);
    assert(exact && !only_prefix);
}

}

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
    let left = b"ab".as_slice();
    let right = b"ac".as_slice();
    let changed = exact_intent_encoding(left, right);
    proof! {
        assert(left@ =~= b"ab"@);
        assert(right@ =~= b"ac"@);
    }
    assert(!changed) by { // checks exact_intent_encoding_rule with ledger_descriptor_client::check_intent_encoding in ledger_descriptor::retained_intents_require_exact_bindings
        assert(left@[1int] != right@[1int]);
    }
    let exact = exact_intent_encoding(left, left);
    let prefix = exact_intent_encoding(left, b"a");
    assert(exact && !prefix);
    let actual = exact_intent_encoding(observed, encoded);
    assert(actual ==> observed@.len() == encoded@.len());
    assert forall |i: int| actual && 0 <= i < encoded@.len() implies #[trigger] observed@[i] == encoded@[i] by {
        assert(observed@[0 + i] == encoded@[i]);
    }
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


pub fn check_descriptor_generation_bytes() {
    let exact = descriptor_generation_bytes(&[0, 0, 0, 0, 0, 0, 1, 2], 258);
    let below = descriptor_generation_bytes(&[0, 0, 0, 0, 0, 0, 1, 2], 259);
    let short = descriptor_generation_bytes(&[1, 2], 0);
    let zero = descriptor_generation_bytes(&[0, 0, 0, 0, 0, 0, 0, 0], 0);
    assert(exact == Some(258) && below.is_none() && short.is_none() && zero == Some(0)); // checks descriptor_generation_bytes_rule with ledger_descriptor_client::check_descriptor_generation_bytes in ledger_descriptor::sqlite_identity_requires_exact_application_version_and_generation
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
    let exact = descriptor_path_matches(&[PathPart::Root], &[PathPart::Root]);
    let only_prefix = descriptor_path_matches(&[PathPart::Root], &[PathPart::Root, PathPart::Parent]);
    assert((actual ==> observed.len() == expected.len()) && exact && !only_prefix); // checks descriptor_path_rule with ledger_descriptor_client::check_descriptor_path in ledger_descriptor::descriptor_bindings_require_the_original_identity
    assert forall |i: int| actual && 0 <= i < expected.len()
        implies path_part_matches(#[trigger] observed@[i], #[trigger] expected@[i]) by {
        assert(path_part_matches(observed@[0 + i], expected@[0 + i]));
    }
}

pub fn check_historical_schema_field(field: &str) {
    use vstd::string::StringSliceAdditionalSpecFns;
    let actual = historical_schema_field_fits(field);
    let empty = historical_schema_field_fits("");
    proof! {
        reveal_strlit("");
        assert("".spec_bytes().len() == 0);
    }
    assert(actual == (field.spec_bytes().len() < 65_537) && empty); // checks historical_schema_field_rule with ledger_descriptor_client::check_historical_schema_field in ledger_descriptor::historical_schema_is_exact_and_bounded
}

pub fn check_unused_historical_ledger(accounting: HistoricalAccounting, tables: [bool; 5]) {
    let ghost bad_accounting = accounting.rows != 1 || accounting.singleton != 1
        || accounting.revision != 0 || accounting.reserved != 0 || accounting.operations != 0
        || accounting.authority != 0 || accounting.terminal != 0;
    let actual = unused_historical_ledger(accounting, tables);
    let accepted = unused_historical_ledger(HistoricalAccounting {
        rows: 1, singleton: 1, revision: 0, reserved: 0, operations: 0, authority: 0, terminal: 0,
    }, [false, false, false, false, false]);
    let retained_process = unused_historical_ledger(HistoricalAccounting {
        rows: 1, singleton: 1, revision: 0, reserved: 0, operations: 0, authority: 0, terminal: 0,
    }, [false, false, false, false, true]);
    assert(accepted && !retained_process && (actual ==> !bad_accounting)); // checks unused_historical_ledger_rule with ledger_descriptor_client::check_unused_historical_ledger in ledger_descriptor::historical_accounting_refuses_any_prior_effect
}

pub fn check_historical_schema_digest(observed: &[u8]) {
    let correct = b"891380e99f4c693476399b7b12b753c66ecd78a536208b5850a1df9e8fa873da".as_slice();
    let actual = historical_schema_digest_matches(observed);
    let exact = historical_schema_digest_matches(correct);
    let empty = historical_schema_digest_matches(&[]);
    proof! {
        assert(correct@ =~= b"891380e99f4c693476399b7b12b753c66ecd78a536208b5850a1df9e8fa873da"@);
    }
    assert(exact && !empty && (actual ==> observed@.len() == 64)); // checks historical_schema_digest_rule with ledger_descriptor_client::check_historical_schema_digest in ledger_descriptor::historical_schema_is_exact_and_bounded
    assert forall |i: int| actual && 0 <= i < 64 implies #[trigger] observed@[i] == correct@[i] by {
        assert(observed@[0 + i] == correct@[i]);
    }
}

pub fn check_barrier_entry(name: &[u8]) {
    let marker = b"mutation-ledger-v2.required.json".as_slice();
    let actual = barrier_entry_matches(name);
    let exact = barrier_entry_matches(marker);
    let alternate = barrier_entry_matches(b"mutation-ledger-v2.current.json");
    proof! {
        assert(marker@ =~= b"mutation-ledger-v2.required.json"@);
    }
    assert(exact && !alternate && (actual ==> name@.len() == marker@.len())); // checks barrier_entry_rule with ledger_descriptor_client::check_barrier_entry in ledger_descriptor::historical_barriers_require_exact_paths_names_and_isolation
    assert forall |i: int| actual && 0 <= i < marker@.len() implies #[trigger] name@[i] == marker@[i] by {
        assert(name@[0 + i] == marker@[i]);
    }
}

pub fn check_barrier_inventory() {
    let isolated = barrier_inventory_matches(false);
    let crowded = barrier_inventory_matches(true);
    assert(isolated && !crowded); // checks barrier_inventory_rule with ledger_descriptor_client::check_barrier_inventory in ledger_descriptor::historical_barriers_require_exact_paths_names_and_isolation
}

pub fn check_barrier_contents(
    path: &[cma_runtime::filesystem_rules::PathPart<'_>],
    historical: &[&[cma_runtime::filesystem_rules::PathPart<'_>]],
    historical_bytes: &[u8],
    current_bytes: &[u8],
) {
    use cma_runtime::filesystem_rules::PathPart;
    let actual = barrier_contents(path, historical, historical_bytes, current_bytes);
    let root: &[PathPart<'_>] = &[PathPart::Root];
    let descendant: &[PathPart<'_>] = &[PathPart::Root, PathPart::Parent];
    let exact = barrier_contents(root, &[descendant, root], &[2], &[4]);
    let prefix = barrier_contents(root, &[descendant], &[2], &[4]);
    let unconverted = barrier_contents(root, &[], &[2], &[4]);
    let ghost correct_selection = exact@ == seq![2u8] && prefix@ == seq![4u8] && unconverted@ == seq![4u8]
        && (historical.len() == 0 ==> actual == current_bytes);
    assert(correct_selection); // checks barrier_contents_rule with ledger_descriptor_client::check_barrier_contents in ledger_descriptor::historical_barriers_require_exact_paths_names_and_isolation
}

pub fn check_fresh_encoding(digest: Option<&str>) {
    let actual = fresh_intent_encoding(digest);
    let actual_literal = fresh_intent_encoding(Some("original"));
    let historical = fresh_intent_encoding(None);
    let ghost correct = (match (digest, &actual) {
        (Some(text), Some(sealed)) => sealed.version == 1 && sealed.digest == text,
        (None, None) => true,
        _ => false,
    }) && (match &actual_literal {
        Some(sealed) => sealed.version == 1 && sealed.digest == "original",
        None => false,
    }) && historical.is_none();
    assert(correct); // checks fresh_encoding_rule with ledger_descriptor_client::check_fresh_encoding in ledger_descriptor::fresh_descriptor_and_encoding_keep_original_identity
}

pub fn check_fresh_descriptor(store: String, home: Option<&str>, path: (u8, u8, u8), generation: u64) {
    let ghost original_store = store;
    let actual = fresh_descriptor::<u8, u8>(store, "sandbox", home, path, generation);
    let ghost correct = match (home, &actual) {
        (None, None) => true,
        (Some(bound), Some(descriptor)) => {
            &&& descriptor.store == original_store && descriptor.sandbox == "sandbox" && descriptor.home == bound
            &&& descriptor.state_root == path.0 && descriptor.home_root == path.1 && descriptor.transfer_root == path.2
            &&& descriptor.version == 4 && descriptor.born == generation && descriptor.admission@ == "fresh"@
            &&& descriptor.pages == 262_144 && descriptor.predecessor.is_none()
        },
        _ => false,
    };
    assert(correct); // checks fresh_descriptor_rule with ledger_descriptor_client::check_fresh_descriptor in ledger_descriptor::fresh_descriptor_and_encoding_keep_original_identity
}

pub fn check_barrier_publication(parent: u8, marker: u8, empty: bool) {
    let actual = barrier_publication(parent, marker, empty);
    let exact = barrier_publication(12u8, 13, true);
    let occupied = barrier_publication(12u8, 13, false);
    assert(actual == (if empty { Some((parent, marker)) } else { None }) && exact == Some((12u8, 13)) && occupied.is_none()); // checks barrier_publication_rule with ledger_descriptor_client::check_barrier_publication in ledger_descriptor::historical_barriers_require_exact_paths_names_and_isolation
}

pub fn check_historical_header() {
    let historical = historical_descriptor_header::<u64>();
    assert(historical.0 == 2 && historical.1.is_none()); // checks historical_descriptor_header_rule with ledger_descriptor_client::check_historical_header in ledger_descriptor::descriptor_marker_plan_preserves_original_order
}

pub fn check_install_parts() {
    let path = descriptor_install_parts();
    assert(path.0@ == "runtime-state"@ && path.1@ == "mutation-ledger-v2.required.json"@); // checks descriptor_install_parts_rule with ledger_descriptor_client::check_install_parts in ledger_descriptor::descriptor_marker_plan_preserves_original_order
}

pub fn check_marker_parts(generation: u64) {
    let (seen, names, marker) = descriptor_marker_parts(generation);
    assert(seen == generation && names@[0]@ == "mutation-authority"@ && names@[1]@ == "runtime-mutations"@ && marker@ == "mutation-ledger-v2.required.json"@); // checks descriptor_marker_parts_rule with ledger_descriptor_client::check_marker_parts in ledger_descriptor::descriptor_marker_plan_preserves_original_order
}

}

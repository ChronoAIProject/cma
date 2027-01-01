use cma_effective_config::checked_build_revision as revision;
use cma_effective_config::checked_canonical as canonical;
use cma_effective_config::checked_descriptor_validity as rules;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;
use vstd::utf8::encode_utf8;

verus! {

pub fn check_hash_domain(domain: canonical::HashDomain) {
    let name = canonical::domain_name(domain);
    let ghost expected = match domain {
        canonical::HashDomain::Effective => "cma-effective-config",
        canonical::HashDomain::Inventory => "cma-config-inventory",
        canonical::HashDomain::Registry => "cma-config-registry",
    };
    assert(name@ == expected@); // checks hash_domain_rule as canonical_domain with check_hash_domain in observation::empty_registry_keeps_distinct_digests_for_each_service
}

proof fn hash_domain_examples() {
    assert(canonical::hash_domain_rule(canonical::HashDomain::Effective, "cma-effective-config"));
    assert(canonical::hash_domain_rule(canonical::HashDomain::Inventory, "cma-config-inventory"));
    assert(canonical::hash_domain_rule(canonical::HashDomain::Registry, "cma-config-registry"));
}

pub fn check_kind_name(kind: rules::Kind) {
    let actual = rules::kind_name(kind);
    let ghost matches_wire = match kind {
        rules::Kind::Bool => actual@ == "bool"@,
        rules::Kind::Integer => actual@ == "integer"@,
        rules::Kind::Duration => actual@ == "duration_ns"@,
        rules::Kind::Float32 => actual@ == "f32"@,
        rules::Kind::Float64 => actual@ == "f64"@,
        rules::Kind::Enum => actual@ == "enum"@,
        rules::Kind::HttpOrigin => actual@ == "http_origin"@,
        rules::Kind::HttpOriginList => actual@ == "http_origin_list"@,
        rules::Kind::Protected => actual@ == "secret"@,
        rules::Kind::Bundle => actual@ == "bundle"@,
        rules::Kind::OptionalBool => actual@ == "optional_bool"@,
        rules::Kind::OptionalInteger => actual@ == "optional_integer"@,
        rules::Kind::OptionalDuration => actual@ == "optional_duration_ns"@,
    };
    assert(matches_wire); // checks kind_name_rule as descriptor_kind with check_kind_name in generated::typed_setting_macros_keep_every_constructor
}

proof fn kind_name_examples() {
    assert(rules::kind_name_rule(rules::Kind::Bool, "bool"));
    assert(rules::kind_name_rule(rules::Kind::OptionalBool, "optional_bool"));
    assert(rules::kind_name_rule(rules::Kind::OptionalDuration, "optional_duration_ns"));
    reveal_strlit("optional_bool");
    reveal_strlit("bool");
    assert("optional_bool"@.len() == 13);
    assert("bool"@.len() == 4);
    assert(!rules::kind_name_rule(rules::Kind::OptionalBool, "bool"));
}

spec fn refused_identifier_byte(byte: u8) -> bool {
    byte < b'-' || byte == b'/' || b'9' < byte < b'A'
        || (b'Z' < byte < b'a' && byte != b'_') || byte > b'z'
}

spec fn expected_identifier(bytes: Seq<u8>, limit: int) -> bool {
    0 < bytes.len() <= limit && !(exists |i: int| 0 <= i < bytes.len()
        && refused_identifier_byte(#[trigger] bytes[i]))
}

proof fn identifier_spelling_agrees(bytes: Seq<u8>, limit: int)
    ensures rules::identifier_bytes(bytes, limit) == expected_identifier(bytes, limit),
{
    assert forall |i: int| 0 <= i < bytes.len() implies
        rules::identifier_byte(#[trigger] bytes[i]) == !refused_identifier_byte(bytes[i]) by {
    }
}

pub fn check_identifier(bytes: &[u8], max_bytes: usize) {
    let accepted = rules::valid_identifier(bytes, max_bytes);
    proof { identifier_spelling_agrees(bytes@, max_bytes as int); }
    assert(accepted == expected_identifier(bytes@, max_bytes as int)); // checks identifier_rule as identifier with check_identifier in setting_names_keep_the_identifier_grammar
}

proof fn identifier_boundaries() {
    let label = Seq::new(32, |_: int| b'A');
    let name = Seq::new(100, |_: int| b'A');
    assert(rules::identifier_rule(label, 32, true));
    assert(rules::identifier_rule(label.push(b'A'), 32, false));
    assert(rules::identifier_rule(name, 100, true));
    assert(rules::identifier_rule(name.push(b'A'), 100, false));
    assert(rules::identifier_rule(seq![b'_'], 1, true));
    assert(rules::identifier_rule(seq![b'_'], 0, false));
    assert(rules::identifier_rule(Seq::<u8>::empty(), 100, false));
    let slash = seq![b'A', b'/'];
    assert(slash[1] == b'/');
    assert(rules::identifier_rule(slash, 100, false));
}

proof fn literal_spelling()
    ensures ".".spec_bytes() == seq![b'.'], "".spec_bytes() == Seq::<u8>::empty(),
{
    reveal_strlit(".");
    assert("."@ =~= seq!['.']);
    assert(encode_utf8(seq!['.']).len() == 1) by (compute);
    assert(encode_utf8(seq!['.'])[0] == b'.') by {
        vstd::utf8::is_ascii_chars_encode_utf8(seq!['.']);
    }
    assert(encode_utf8(seq!['.']) =~= seq![b'.']);

    reveal_strlit("");
    assert(""@ =~= Seq::<char>::empty());
    assert(encode_utf8(Seq::<char>::empty()).len() == 0) by (compute);
    assert(encode_utf8(Seq::<char>::empty()) =~= Seq::<u8>::empty());
}

proof fn descriptor_boundaries() {
    literal_spelling();
    assert(rules::descriptor_rule(".", seq![], seq![], false, false, true));
    assert(rules::descriptor_rule(".", seq!["."], seq!["."], true, true, true));
    assert(!rules::descriptor_rule(".", seq![], seq![], true, false, true));
    assert(!rules::descriptor_rule(".", seq![], seq![], false, true, true));
    assert(rules::descriptor_rule("", seq![], seq![], false, false, false));
    let invalid_tail = seq![".", ""];
    assert(invalid_tail[1] == "");
    assert(rules::descriptor_rule(".", invalid_tail, seq![], false, false, false));
    assert(rules::descriptor_rule(".", seq![], invalid_tail, false, false, false));
}

pub fn check_descriptor(
    name: &str,
    dependencies: &[&str],
    labels: &[&str],
    deferred: bool,
    has_reason: bool,
) {
    let accepted = rules::valid_descriptor(name, dependencies, labels, deferred, has_reason);
    let ghost deps = dependencies@;
    let ghost choices = labels@;
    proof {
        identifier_spelling_agrees(name.spec_bytes(), 100);
        assert forall |i: int| 0 <= i < deps.len() implies
            rules::name_rule(#[trigger] deps[i]) == expected_identifier(deps[i].spec_bytes(), 100) by {
            identifier_spelling_agrees(deps[i].spec_bytes(), 100);
        }
        assert forall |i: int| 0 <= i < choices.len() implies
            rules::label_rule(#[trigger] choices[i]) == expected_identifier(choices[i].spec_bytes(), 32) by {
            identifier_spelling_agrees(choices[i].spec_bytes(), 32);
        }
    }
    let ghost expected = expected_identifier(name.spec_bytes(), 100)
        && !(exists |i: int| 0 <= i < deps.len()
            && !expected_identifier((#[trigger] deps[i]).spec_bytes(), 100))
        && !(exists |i: int| 0 <= i < choices.len()
            && !expected_identifier((#[trigger] choices[i]).spec_bytes(), 32))
        && (deferred ==> has_reason) && (has_reason ==> deferred);
    assert(accepted == expected); // checks descriptor_rule as descriptor with check_descriptor in descriptor_lists_and_deferred_phase_keep_their_boundaries
}

pub fn check_label_at(labels: &[&'static str], index: usize) {
    let label = rules::checked_label(labels, index);
    let ghost choices = labels@;
    let ghost offset = index as int;
    proof {
        if offset < choices.len() {
            identifier_spelling_agrees(choices[offset].spec_bytes(), 32);
        }
    }
    let ghost expected = if offset < choices.len()
        && expected_identifier(choices[offset].spec_bytes(), 32)
    {
        Some(choices[offset])
    } else {
        None
    };
    assert(label == expected); // checks label_at with check_label_at in label_spelling_and_projection_keep_the_literal_contract
}

proof fn label_selection_boundaries() {
    literal_spelling();
    let labels = seq![".", ""];
    assert(rules::label_at(labels, 0, Some(".")));
    assert(rules::label_at(labels, 1, None));
    assert(rules::label_at(labels, 2, None));
    let valid_last = seq!["", "."];
    assert(rules::label_at(valid_last, 1, Some(".")));
    assert(rules::label_at(valid_last, 2, None));
}

pub fn check_descriptor_instance(descriptor: &cma_effective_config::Descriptor) {
    let accepted = rules::validate_descriptor(descriptor);
    let ghost fields = rules::descriptor_input(descriptor);
    assert(rules::descriptor_rule(fields.0, fields.1, fields.2, fields.3 is Deferred, fields.4 is Some, accepted)); // checks valid_descriptor_instance as descriptor_instance with check_descriptor_instance in observation::marking_has_exact_deferred_reason_and_never_asserts_effectiveness
}

pub fn check_build_revision(bytes: &[u8]) {
    let accepted = revision::valid_build_revision(bytes);
    let ghost input = bytes@;
    let ghost invalid_byte = exists |index: int| 0 <= index < input.len()
        && (#[trigger] input[index] < b'0' || (b'9' < input[index] < b'A')
            || (b'F' < input[index] < b'a') || input[index] > b'f');
    assert(accepted == ((input.len() == 40 || input.len() == 64) && !invalid_byte)); // checks build_revision_rule as build_revision with check_build_revision in snapshot_metadata_accepts_only_full_ascii_hex_revisions
}

pub fn check_canonical_revision(input: &[u8]) {
    let result = revision::canonical_build_revision(input);
    let ghost exact = match &result {
        Some(output) => {
            &&& output@.len() == input@.len()
            &&& forall |index: int| 0 <= index < input@.len() ==>
                #[trigger] output@[index] == if 65 <= input@[index] <= 70 {
                    (input@[index] + 32) as u8
                } else {
                    input@[index]
                }
        },
        None => !revision::build_revision_rule(input@, true),
    };
    assert(exact); // checks canonical_revision_rule as canonical_revision with check_canonical_revision in snapshot_metadata_accepts_only_full_ascii_hex_revisions
}

proof fn build_revision_boundaries() {
    let forty = Seq::new(40, |_: int| b'F');
    let sixty_four = Seq::new(64, |_: int| b'0');
    assert(revision::build_revision_rule(forty, true));
    assert(revision::build_revision_rule(forty.drop_last(), false));
    assert(revision::build_revision_rule(forty.push(b'0'), false));
    assert(revision::build_revision_rule(sixty_four, true));
    assert(revision::build_revision_rule(sixty_four.drop_last(), false));
    assert(revision::build_revision_rule(sixty_four.push(b'0'), false));
    let bad_final_byte = sixty_four.update(63, b'g');
    assert(bad_final_byte[63] == b'g');
    assert(revision::build_revision_rule(bad_final_byte, false));
}

}

include!("observation_client.rs");
include!("projection_client.rs");
include!("snapshot_client.rs");
include!("wire_variants_client.rs");

use cma_effective_config::{Descriptor, Service};

verus! {

pub fn check_registered(row: &Descriptor, name: &str)
    requires rules::descriptor_input(row).0@ == name@,
{
    let rows = [row];
    let found = canonical::contains_name(&rows, name);
    assert(found); // checks registered with check_registered in observation::registry_self_edges_fail_and_dependency_order_stays_literal
}

pub fn check_first_bad_dependency(row: &Descriptor, rows: &[&Descriptor]) {
    let result = canonical::validate_dependencies(rows, row);
    assert(result is None ==> (forall |i: int| 0 <= i < rules::descriptor_input(row).1.len() ==> !#[trigger] canonical::invalid_edge(rows@, row, i))); // checks first_bad_dependency as first-bad-dependency with check_first_bad_dependency in observation::registry_self_edges_fail_and_dependency_order_stays_literal
}

pub fn check_registry_validation(row: &Descriptor) {
    let rows = [row, row];
    let result = canonical::validate_sorted(&rows);
    proof {
        assert(rows@ =~= seq![row, row]);
        assert(canonical::duplicate_at(rows@, 1));
        assert(!canonical::no_duplicates_before(rows@, 2));
    }
    assert(result == Err(canonical::RegistryRefusal::Duplicate(1))); // checks registry_validation as registry-validation with check_registry_validation in observation::registry_self_edges_fail_and_dependency_order_stays_literal
}

pub fn check_dependency_lengths(first: &str, second: &str)
    requires first.spec_bytes().len() == 3, second.spec_bytes().len() == 2,
{
    let dependencies = [first, second];
    let bound = canonical::dependency_bound(&dependencies);
    proof {
        reveal_with_fuel(canonical::dependency_bytes, 3);
        assert(dependencies@ =~= seq![first, second]);
        assert(canonical::dependency_bytes(dependencies@, 2) == 11);
    }
    assert(bound == Some(11)); // checks dependency_lengths as dependency-lengths with check_dependency_lengths in observation::registry_self_edges_fail_and_dependency_order_stays_literal
}

pub fn check_estimated_row(row: &Descriptor)
    requires
        rules::descriptor_input(row).0.spec_bytes().len() == 1,
        rules::descriptor_input(row).1.len() == 0,
        rules::protection_input(row).0 is Bool,
        !rules::descriptor_protection(row, true),
{
    let bound = canonical::row_bound(row);
    proof {
        assert(canonical::dependency_bytes(rules::descriptor_input(row).1, 0) == 0);
    }
    assert(canonical::measured(bound, 252 + "bool".spec_bytes().len() as int)); // checks estimated_row as estimated-row with check_estimated_row in observation::registry_budget_keeps_the_value_kind_allowances
}

pub fn check_registry_estimate() {
    let bound = canonical::snapshot_bound(&[]);
    assert(bound == Ok(1024)); // checks registry_estimate as registry-estimate with check_registry_estimate in observation::registry_budget_preserves_the_exact_limit
}

pub fn check_descriptor_identity_protection(descriptor: &Descriptor) {
    let result = rules::is_protected(descriptor);
    let ghost inputs = rules::protection_input(descriptor);
    assert(cma_effective_config::checked_observation::descriptor_protection_rule(inputs.0, inputs.1, result)); // checks descriptor_protection as descriptor-protection with check_descriptor_identity_protection in observation::projection_refusals_distinguish_missing_value_and_protected_input
}

pub fn check_publication_row(descriptor: &Descriptor) {
    let evidence = canonical::Observed { state: cma_effective_config::State::Effective, origin: Some(cma_effective_config::Origin::Env), value: None };
    let row = canonical::Row::new(descriptor, evidence);
    let ghost redaction = match row.value {
        canonical::RowValue::Redacted(text) => text@ == "[REDACTED]"@,
        canonical::RowValue::Original(_) => false,
    };
    assert(row.redacted && redaction); // checks publication_row as publication-row with check_publication_row in observation::projection_refusals_distinguish_missing_value_and_protected_input
}

pub fn check_public_wire_value(value: &canonical::PublicValue) {
    use cma_effective_config::checked_projection::{public_value_wire, PublicValueWire};
    let wire = public_value_wire(value);
    let ghost exact = match (value, &wire) {
        (canonical::PublicValue::Null, PublicValueWire::Unit) => true,
        (canonical::PublicValue::Boolean(original), PublicValueWire::Boolean(actual)) => original == actual,
        (canonical::PublicValue::Text(original), PublicValueWire::Text(actual)) => original@ == actual@,
        (canonical::PublicValue::List(original), PublicValueWire::List(actual)) => original@ =~= actual@,
        _ => false,
    };
    assert(exact); // checks public_value_wire_rule as public-wire-value with check_public_wire_value in observation::canonical_domains_keep_literal_inputs_and_distinct_hashes
}

pub fn check_row_value_wire(value: &canonical::RowValue) {
    let actual = canonical::row_value_wire(value);
    let ghost exact = match (value, &actual) {
        (canonical::RowValue::Redacted(original), canonical::RowValueWire::Redacted(text)) => original@ == text@,
        (canonical::RowValue::Original(original), canonical::RowValueWire::Original(actual)) => original == *actual,
        _ => false,
    };
    assert(exact); // checks row_value_wire_rule as row-wire-value with check_row_value_wire in observation::projection_refusals_distinguish_missing_value_and_protected_input
}

pub fn check_unresolved_names(row: canonical::Row)
    requires !row.protected && row.redacted,
{
    let rows = [row];
    let names = canonical::collect_unresolved(&rows);
    proof {
        reveal_with_fuel(cma_effective_config::checked_canonical::unresolved_prefix, 2);
        assert(rows@ =~= seq![row]);
    }
    assert(names@ =~= seq![row.name]); // checks unresolved_names as unresolved-names with check_unresolved_names in observation::projection_refusals_distinguish_missing_value_and_protected_input
}

pub fn check_encoded_stream(sink: &mut canonical::ByteSink) {
    let ghost original = canonical::written(sink);
    canonical::write_encoded(sink, canonical::HashDomain::Registry, br#""web-build""#, b"[]");
    assert(canonical::written(sink) =~= original + b"[\""@ + "cma-config-registry".spec_bytes() + b"\",1,"@ + br#""web-build""#@ + b","@ + b"[]"@ + b"]"@); // checks encoded_stream as encoded-stream with check_encoded_stream in observation::empty_registry_publishes_literal_canonical_digests_and_payload
}

pub fn check_canonical_tuple() {
    let input = canonical::hash_input(canonical::HashDomain::Inventory, Service::WebBuild, 17u16);
    assert(input.0 is Inventory && input.1 is WebBuild && input.2 == 17); // checks canonical_tuple as canonical-tuple with check_canonical_tuple in observation::empty_registry_publishes_literal_canonical_digests_and_payload
}

pub fn check_snapshot_partition(first: canonical::Row, middle: canonical::Row, last: canonical::Row)
    requires !first.effect, middle.effect, !last.effect,
{
    let rows = [first, middle, last];
    let (effects, settings) = cma_effective_config::checked_snapshot::partition_rows(&rows);
    proof {
        use cma_effective_config::checked_snapshot::rows_with_effect;
        reveal_with_fuel(rows_with_effect, 4);
        assert(rows@ =~= seq![first, middle, last]);
        let ghost prefix = rows@.drop_last();
        let ghost initial = prefix.drop_last();
        assert(prefix =~= seq![first, middle]);
        assert(initial =~= seq![first]);
        assert(initial.drop_last() =~= Seq::empty());
        assert(rows_with_effect(rows@, true) =~= seq![middle]);
        assert(rows_with_effect(rows@, false) =~= seq![first, last]);
    }
    assert(effects@.len() == 1 && *effects@[0] == middle && settings@.len() == 2 && *settings@[0] == first && *settings@[1] == last); // checks row_partition_rule as snapshot-partition with check_snapshot_partition in observation::inventory_fingerprint_interleaves_effects_with_settings_before_partition
}

pub fn check_effective_entries(row: canonical::Row)
    requires row.state@ == "effective"@ && !row.redacted && !row.container,
{
    let rows = [row];
    let entries = canonical::select_effective(&rows);
    proof {
        reveal_with_fuel(canonical::selected_entries, 2);
        assert(rows@ =~= seq![row]);
    }
    assert(entries@.len() == 1 && entries@[0].0 == row.name && entries@[0].1 == row.kind && *entries@[0].2 == row.value); // checks effective_entries as effective-entries with check_effective_entries in observation::inventory_fingerprint_interleaves_effects_with_settings_before_partition
}

pub fn check_descriptor_name_order() {
    use std::cmp::Ordering;
    let shorter: &[u8] = &[b'a', b'b'];
    let longer: &[u8] = &[b'a', b'b', b'c'];
    let later: &[u8] = &[b'a', b'c'];
    let prefix = canonical::compare_names(shorter, longer);
    let greater = canonical::compare_names(later, shorter);
    let equal = canonical::compare_names(shorter, shorter);
    proof {
        assert(shorter@ =~= seq![b'a', b'b']);
        assert(longer@ =~= seq![b'a', b'b', b'c']);
        assert(later@ =~= seq![b'a', b'c']);
        assert(canonical::same_prefix(shorter@, longer@, 2));
        assert(canonical::same_prefix(shorter@, later@, 1));
        assert(shorter@[1] < later@[1]);
        assert(canonical::name_less(shorter@, longer@));
        assert(canonical::name_less(shorter@, later@));
    }
    assert(prefix == Ordering::Less && greater == Ordering::Greater && equal == Ordering::Equal); // checks name_order as registry-name-order with check_descriptor_name_order in observation::registry_self_edges_fail_and_dependency_order_stays_literal
}

pub fn check_original_registry_order(earlier: &Descriptor, later: &Descriptor)
    requires
        canonical::descriptor_bytes(earlier) =~= seq![b'a'],
        canonical::descriptor_bytes(later) =~= seq![b'b'],
{
    let originals: &[&Descriptor] = &[later, earlier];
    let duplicate = canonical::checked_registry_order(originals, &[1, 1]);
    let ordered = canonical::checked_registry_order(originals, &[1, 0]);
    proof {
        let a = canonical::descriptor_bytes(earlier);
        let b = canonical::descriptor_bytes(later);
        assert(a[0] < b[0]);
        assert(canonical::name_less(a, b));
        assert(!canonical::name_less(b, a));
        assert(originals@ =~= seq![later, earlier]);
        assert(!canonical::ordered_prefix(originals@, seq![1usize, 1usize], 2));
        assert(canonical::ordered_prefix(originals@, seq![1usize, 0usize], 2));
    }
    assert(duplicate.is_none() && (ordered matches Some(rows) && rows@ =~= seq![earlier, later])); // checks registry_order as registry-permutation with check_original_registry_order in observation::registry_self_edges_fail_and_dependency_order_stays_literal
}

pub fn check_registry_entry(row: &Descriptor) {
    let entry = canonical::describe_registry_row(row);
    assert(entry.6 == 1); // checks registry_entry as registry-entry with check_registry_entry in observation::registry_self_edges_fail_and_dependency_order_stays_literal
}

pub fn check_registry_entries() {
    let entries = canonical::collect_registry_entries(&[]);
    assert(entries@.len() == 0); // checks registry_entries as registry-entries with check_registry_entries in observation::registry_self_edges_fail_and_dependency_order_stays_literal
}

pub fn check_effective_digest_input() {
    let input = canonical::effective_input(Service::WebBuild, &[]);
    assert(input.0 is Effective); // checks effective_digest_input as effective-digest-input with check_effective_digest_input in observation::empty_registry_publishes_literal_canonical_digests_and_payload
}

pub fn check_inventory_digest_input() {
    let input = canonical::inventory_input(Service::WebBuild, &[]);
    assert(input.0 is Inventory); // checks inventory_digest_input as inventory-digest-input with check_inventory_digest_input in observation::empty_registry_publishes_literal_canonical_digests_and_payload
}

pub fn check_registry_digest_input() {
    let input = canonical::registry_input(Service::WebBuild, &[]);
    assert(input.0 is Registry); // checks registry_digest_input as registry-digest-input with check_registry_digest_input in observation::empty_registry_publishes_literal_canonical_digests_and_payload
}

pub fn check_registry_refusal_precedes_bound(row: &Descriptor) {
    let rows = [row, row];
    let result = canonical::checked_registry_bound(&rows);
    proof {
        assert(rows@ =~= seq![row, row]);
        assert(canonical::duplicate_at(rows@, 1));
        assert(!canonical::no_duplicates_before(rows@, 2));
    }
    assert(result == Err(cma_effective_config::EncodeError::InvalidRegistry)); // checks checked_registry_estimate as checked-registry-estimate with check_registry_refusal_precedes_bound in observation::registry_budget_preserves_the_exact_limit
}

pub fn check_append_bytes(sink: &mut canonical::ByteSink, input: &[u8]) {
    let ghost before = canonical::written(sink);
    sink.append(input);
    assert(canonical::written(sink) =~= before + input@); // checks appended as append-bytes with check_append_bytes in observation::empty_registry_publishes_literal_canonical_digests_and_payload
}

pub fn check_descriptor_fields(descriptor: &Descriptor) {
    let fields = rules::descriptor_fields(descriptor);
    assert(fields.name == rules::descriptor_input(descriptor).0); // checks descriptor_fields_rule as descriptor-fields with check_descriptor_fields in observation::registry_self_edges_fail_and_dependency_order_stays_literal
}

}

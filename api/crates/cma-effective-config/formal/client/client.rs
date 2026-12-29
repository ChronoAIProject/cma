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

use cma_agent_manager::{
    bundle_boolean, bundle_boolean_fields, bundle_entry_number, bundle_entry_value, bundle_input, bundle_key_kind, bundle_pair_fields, bundle_retired_lookup, bundle_source_invalid,
    bundle_source_limit, bundle_source_shape, bundle_standalone_source, bundle_suffix,
    folded_bundle_sources, insert_numbered_source, numbered_bundle_sources, numbered_name,
    part_value, BundleInput, BundleSettingKind, BundleSuffix, EntryRefusal, NumberedName,
};
use vstd::prelude::*;

verus! {
pub fn check_numbered_name() {
    let other: &[u8] = &[88, 49];
    let zero: &[u8] = &[67, 48];
    let one: &[u8] = &[67, 49];
    let prefix: &[u8] = &[67];
    let irrelevant = numbered_name(other, prefix);
    let invalid = numbered_name(zero, prefix);
    let part = numbered_name(one, prefix);
    proof {
        reveal_with_fuel(part_value, 3);
        assert(other@ =~= seq![88u8, 49]);
        assert(zero@ =~= seq![67u8, 48]);
        assert(one@ =~= seq![67u8, 49]);
        assert(prefix@ =~= seq![67u8]);
        assert(zero@.skip(1) =~= seq![48u8]);
        assert(one@.skip(1) =~= seq![49u8]);
    }
    assert(irrelevant is Unrelated && invalid is Invalid && part is Part); // checks numbered_name_rule as numbered_name_rule with feature_bundle_client::check_numbered_name in startup_boundary::bundle_parts_keep_canonical_numbering_and_source_precedence
    assert(match part { NumberedName::Part(number) => number == 1, _ => false });
}

pub fn check_source_order() {
    let mut parts = Vec::new();
    insert_numbered_source(&mut parts, 3, "three".to_owned());
    proof {
        assert(parts@.len() == 1 && parts@[0].0 == 3);
    }
    insert_numbered_source(&mut parts, 1, "one".to_owned());
    proof {
        reveal_strlit("one");
        assert(parts@.len() == 2 && parts@[0].0 == 1 && parts@[0].1@ == "one"@ && parts@[1].0 == 3);
    }
    insert_numbered_source(&mut parts, 3, "three replacement".to_owned());
    proof { reveal_strlit("one"); reveal_strlit("three replacement"); }
    let ghost claim = parts@.len() == 2 && parts@[0].0 == 1 && parts@[0].1@ == "one"@
        && parts@[1].0 == 3 && parts@[1].1@ == "three replacement"@;
    assert(claim); // checks numbered_source_insert_rule as numbered_source_insert_rule with feature_bundle_client::check_source_order in startup_boundary::bundle_parts_keep_canonical_numbering_and_source_precedence
}

pub fn check_bundle_sources(names: &[String]) {
    let actual = numbered_bundle_sources(names);
    let ghost observed = actual;
    let ghost claim = match observed {
        None => exists|i: int| 0 <= i < names.len() && bundle_source_invalid(#[trigger] names@[i]),
        Some(sources) => forall|i: int, j: int| #![trigger sources@[i], sources@[j]]
            0 <= i < j < sources.len() ==> sources@[i].0 < sources@[j].0,
    };
    assert(claim); // checks numbered_bundle_sources_rule as numbered_bundle_sources_rule with feature_bundle_client::check_bundle_sources in startup_boundary::bundle_parts_keep_canonical_numbering_and_source_precedence
    let no_names: &[String] = &[];
    let empty = numbered_bundle_sources(no_names);
    let ghost empty_result = empty;
    proof {
        assert(no_names@ =~= Seq::<String>::empty());
        assert(folded_bundle_sources(no_names@) =~= Seq::<(u64, String)>::empty());
        if empty_result is Some {
            assert(bundle_source_shape(empty_result->0@).len() == empty_result->0@.len());
        }
    }
    assert(empty_result is Some && empty_result->0@.len() == 0);
}

pub fn check_retired() {
    let removed = bundle_retired_lookup("old", &["old", "older"], Some("true"));
    let keep = bundle_retired_lookup("other", &["old", "older"], Some("false"));
    let absent = bundle_retired_lookup("other", &["old"], None);
    proof { reveal_strlit("old"); reveal_strlit("older"); reveal_strlit("other"); }
    assert(removed is None && keep == Some("false") && absent is None); // checks bundle_retired_lookup_rule as bundle_retired_lookup_rule with feature_bundle_client::check_retired in startup_boundary::bundle_parts_keep_canonical_numbering_and_source_precedence
}

pub fn check_standalone_source(source: &str) {
    let numbered = bundle_standalone_source(source);
    let ghost claim = match numbered { None => source@ == "CHRONO_FEATURE_SWITCHES"@, Some(name) =>
        source@ != "CHRONO_FEATURE_SWITCHES"@ && name@ == source@ };
    assert(claim); // checks bundle_standalone_source_rule as bundle_standalone_source_rule with feature_bundle_client::check_standalone_source in startup_boundary::bundle_parts_keep_canonical_numbering_and_source_precedence
    let base = bundle_standalone_source("CHRONO_FEATURE_SWITCHES");
    let part = bundle_standalone_source("CHRONO_FEATURE_SWITCHES_2");
    proof { reveal_strlit("CHRONO_FEATURE_SWITCHES"); reveal_strlit("CHRONO_FEATURE_SWITCHES_2"); }
    assert(base is None && part is Some && part->0@ == "CHRONO_FEATURE_SWITCHES_2"@);
}

pub fn check_suffix(raw: &str) {
    let tail = bundle_suffix(raw);
    let ghost claim = match tail {
        BundleSuffix::End => forall|i: int| 0 <= i < raw@.len() ==> (#[trigger] raw@[i]).is_whitespace(),
        BundleSuffix::Invalid => exists|i: int| 0 <= i < raw@.len() && !(#[trigger] raw@[i]).is_whitespace() && raw@[i] != ',',
        BundleSuffix::AfterComma(n) => exists|i: int| 0 <= i < raw@.len() && #[trigger] raw@[i] == ','
            && n as int == vstd::utf8::encode_utf8(raw@.take(i)).len() + 1,
    };
    assert(claim); // checks bundle_suffix_rule as bundle_suffix_rule with feature_bundle_client::check_suffix in feature_bundles_report_empty_unknown_invalid_and_duplicate_entries
    let comma = bundle_suffix(" ,x");
    let end = bundle_suffix("");
    let junk = bundle_suffix(" a");
    proof {
        reveal_strlit(" ,x"); reveal_strlit(""); reveal_strlit(" a");
        assert(" ,x"@ =~= seq![' ', ',', 'x']);
        assert(" a"@ =~= seq![' ', 'a']);
        assert(""@ =~= Seq::<char>::empty());
        assert(!cma_agent_manager::bundle_json_whitespace(" ,x"@, 3));
        assert(!cma_agent_manager::bundle_json_whitespace(" a"@, 2));
        assert(" ,x"@[0].is_whitespace());
        assert(!" ,x"@[1].is_whitespace());
        assert(" a"@[0].is_whitespace());
        assert(!" a"@[1].is_whitespace());
        if comma is Invalid {
            let pos = choose|pos: int| 0 <= pos < 3
                && cma_agent_manager::bundle_json_whitespace(" ,x"@, pos)
                && !(" ,x"@[pos]).is_whitespace() && " ,x"@[pos] != ',';
            assert(pos != 0 && pos != 1);
            assert(!cma_agent_manager::bundle_json_whitespace(" ,x"@, pos));
        }
        if junk is AfterComma {
            let pos = choose|pos: int| 0 <= pos < 2 && " a"@[pos] == ',';
            assert(" a"@[pos] != ',');
        }
    }
    assert(comma is AfterComma && end is End && junk is Invalid);
}

pub fn check_bundle_pair(entry: &str) {
    let fields = bundle_pair_fields(entry);
    let ghost raw = vstd::utf8::encode_utf8(entry@);
    let ghost claim = match fields {
        None => true,
        Some((key, value)) =>
            raw == vstd::utf8::encode_utf8(key@) + seq![61u8] + vstd::utf8::encode_utf8(value@),
    };
    proof {
        if let Some((key, value)) = fields {
            let cut = vstd::utf8::encode_utf8(key@).len() as int;
            let name = vstd::utf8::encode_utf8(key@);
            let tail = vstd::utf8::encode_utf8(value@);
            if raw[cut] == 61 && name == raw.take(cut) && tail == raw.skip(cut + 1) {
                assert(raw =~= name + seq![61u8] + tail);
            }
        }
    }
    assert(claim); // checks bundle_pair_fields_rule as bundle_pair_fields_rule with feature_bundle_client::check_bundle_pair in feature_bundles_report_empty_unknown_invalid_and_duplicate_entries
    let empty = bundle_pair_fields("");
    proof { reveal_strlit(""); }
    assert(empty is None);
}

pub fn check_boolean(raw: &str) {
    let parsed = bundle_boolean(raw);
    let ghost observed = parsed;
    let ghost claim = match observed {
        Some((value, _)) => value@ == "true"@ || value@ == "false"@,
        None => true,
    };
    assert(claim); // checks bundle_boolean_rule as bundle_boolean_rule with feature_bundle_client::check_boolean in feature_bundles_report_empty_unknown_invalid_and_duplicate_entries
}

pub fn check_boolean_fields(raw: &str) {
    let (value, rest) = bundle_boolean_fields(raw);
    let ghost text = vstd::utf8::encode_utf8(raw@);
    let ghost first = vstd::utf8::encode_utf8(value@);
    let ghost claim = match rest {
        None => first == text && !text.contains(44),
        Some(tail) => vstd::utf8::encode_utf8(tail@) == text.skip(first.len() as int + 1)
            && !first.contains(44),
    };
    assert(claim); // checks bundle_boolean_fields_rule as bundle_boolean_fields_rule with feature_bundle_client::check_boolean_fields in feature_bundles_report_empty_unknown_invalid_and_duplicate_entries
    let empty = bundle_boolean_fields("");
    proof {
        reveal_strlit("");
        assert(""@ =~= Seq::<char>::empty());
        assert(vstd::utf8::encode_utf8(Seq::<char>::empty()).len() == 0) by (compute);
    }
    assert(empty.1 is None);
}

pub fn check_bundle_key(name: &str, text: &[&str], supported: &[&str], retired: &[&str]) {
    let kind = bundle_key_kind(name, text, supported, retired);
    let ghost expected_text = exists|i: int| 0 <= i < text.len() && (#[trigger] text@[i])@ == name@;
    assert((kind is String) == expected_text); // checks bundle_key_rule as bundle_key_rule with feature_bundle_client::check_bundle_key in feature_bundles_report_empty_unknown_invalid_and_duplicate_entries
    let string = bundle_key_kind("setting", &["setting"], &["setting"], &["setting"]);
    let present = bundle_key_kind("setting", &[], &["setting"], &["setting"]);
    let removed = bundle_key_kind("setting", &[], &[], &["setting"]);
    let unknown = bundle_key_kind("setting", &[], &[], &[]);
    proof { reveal_strlit("setting"); }
    assert(string is String && present is Boolean && removed is Retired && unknown is Unsupported);
}

pub fn check_entry_number(previous: usize) {
    let next = bundle_entry_number(previous);
    let ghost claim = match next { None => previous == usize::MAX, Some(number) => number as int - 1 == previous as int };
    assert(claim); // checks bundle_entry_number_rule as bundle_entry_number_rule with feature_bundle_client::check_entry_number in feature_bundles_report_empty_unknown_invalid_and_duplicate_entries
    let first = bundle_entry_number(0);
    let overflow = bundle_entry_number(usize::MAX);
    assert(first == Some(1usize) && overflow is None);
}

pub fn check_bundle_entry() {
    let invalid = bundle_entry_value(BundleSettingKind::Boolean, None, Some("true"));
    let valid_value = Some(("false".to_owned(), Some("next")));
    let accepted = bundle_entry_value(BundleSettingKind::Boolean, valid_value, None);
    let repeated = bundle_entry_value(
        BundleSettingKind::Boolean, Some(("false".to_owned(), None)), Some("true"),
    );
    let ghost result = accepted;
    proof { reveal_strlit("false"); reveal_strlit("next"); }
    let ghost claim = match result {
        Ok((value, tail)) => value@ == "false"@ && tail == Some("next"),
        Err(_) => false,
    };
    assert(claim); // checks bundle_entry_value_rule as bundle_entry_value_rule with feature_bundle_client::check_bundle_entry in feature_bundles_report_empty_unknown_invalid_and_duplicate_entries
    let ghost invalid_result = invalid;
    let ghost repeated_result = repeated;
    assert(invalid_result == Err(EntryRefusal::Boolean) && repeated_result == Err(EntryRefusal::Duplicate));
}

pub fn check_bundle_limit(source: &str) {
    let max_bytes = bundle_source_limit(source);
    let ghost limit = if source@ == "CHRONO_FEATURE_SWITCHES"@ { 16_384usize } else { 4_096usize };
    assert(max_bytes == limit); // checks bundle_source_limit_rule as bundle_source_limit_rule with feature_bundle_client::check_bundle_limit in startup_boundary::bundle_parts_keep_canonical_numbering_and_source_precedence
    let base = bundle_source_limit("CHRONO_FEATURE_SWITCHES");
    let part = bundle_source_limit("CHRONO_FEATURE_SWITCHES_2");
    proof { reveal_strlit("CHRONO_FEATURE_SWITCHES"); reveal_strlit("CHRONO_FEATURE_SWITCHES_2"); }
    assert(base == 16_384 && part == 4_096);
}

pub fn check_bundle_input() {
    let too_large = bundle_input("  ", 1);
    let empty = bundle_input("", 1);
    let parse = bundle_input("x", 1);
    let ghost parsed = parse;
    proof {
        reveal_strlit("  "); reveal_strlit(""); reveal_strlit("x");
        assert(vstd::utf8::is_ascii_chars("  "@) && vstd::utf8::is_ascii_chars("x"@));
        vstd::utf8::is_ascii_chars_encode_utf8("  "@);
        vstd::utf8::is_ascii_chars_encode_utf8("x"@);
        assert(""@ =~= Seq::<char>::empty());
        assert(vstd::utf8::encode_utf8(Seq::<char>::empty()).len() == 0) by (compute);
        assert(!cma_agent_manager::config_whitespace("x"@, 0, 1));
        if let BundleInput::Parse(text) = parsed {
            let (low, high) = choose|low: int, high: int| #![trigger "x"@.subrange(low, high)]
                0 <= low < high <= 1 && text@ == "x"@.subrange(low, high);
            assert(low == 0 && high == 1 ==> text@ == "x"@);
        }
    }
    let ghost claim = match parsed { BundleInput::Parse(text) => text@ == "x"@, _ => false };
    let ghost oversize_result = too_large;
    let ghost empty_result = empty;
    assert(oversize_result is Oversized && empty_result is Empty && claim); // checks bundle_input_rule as bundle_input_rule with feature_bundle_client::check_bundle_input in feature_bundles_report_empty_unknown_invalid_and_duplicate_entries
}
}

//! Plain boundaries around feature bundle source selection and codec offsets.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("feature_bundle_decision_spec.rs");

use crate::access_config_decision::has_byte_prefix;
use crate::bundle_part::bundle_part_number;
use crate::startup_gate_decision::{contains_switch_name, standalone_conflicts};
use crate::feature_validation::bundle_start;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum NumberedName {
    Unrelated,
    Invalid,
    Part(u64),
}

// Rule — Parse a numbered suffix only on names starting with the exact part prefix.
#[cfg_attr(verus_keep_ghost, verus_spec(part => ensures numbered_name_rule(name@, prefix@, part)))]
pub fn numbered_name(name: &[u8], prefix: &[u8]) -> NumberedName {
    if !has_byte_prefix(name, prefix) {
        return NumberedName::Unrelated;
    }
    let (_, suffix) = name.split_at(prefix.len());
    match bundle_part_number(suffix) {
        Some(number) => NumberedName::Part(number),
        None => NumberedName::Invalid,
    }
}

// Rule — Insert a source before larger numbers and replace only its own number if present.
#[cfg_attr(verus_keep_ghost, verus_spec(
    requires numbered_sources_sorted(old(parts)@),
    ensures numbered_source_insert_rule(old(parts)@, number, name, final(parts)@),
))]
pub fn insert_numbered_source(parts: &mut Vec<(u64, String)>, number: u64, name: String) {
    let mut index = 0;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! { let ghost before = parts@; }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= parts.len(), parts@ == before, numbered_sources_sorted(before),
            forall|i: int| 0 <= i < index ==> (#[trigger] parts@[i]).0 < number,
        ensures index < parts.len() ==> parts@[index as int].0 >= number,
        decreases parts.len() - index,
    ))]
    while index < parts.len() {
        if parts[index].0 >= number {
            break;
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! { let ghost entry = (number, name); }
    if index < parts.len() && parts[index].0 == number {
        parts[index] = (number, name);
    } else {
        parts.insert(index, (number, name));
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        proof fn lemma_numbered_insert_sorted(
            before: Seq<(u64, String)>, number: u64, name: String, cut: int, after: Seq<(u64, String)>,
        )
            requires numbered_sources_sorted(before), bundle_source_position(before, number, cut),
                after == bundle_source_insert_at(before, number, name, cut),
            ensures numbered_sources_sorted(after),
        {
            if cut < before.len() && before[cut].0 == number {
                assert forall|i: int, j: int| #![trigger after[i], after[j]]
                    0 <= i < j < after.len() implies after[i].0 < after[j].0 by {
                    assert(after[i].0 == before[i].0 && after[j].0 == before[j].0);
                };
            } else {
                before.insert_ensures(cut, (number, name));
                assert forall|i: int, j: int| #![trigger after[i], after[j]]
                    0 <= i < j < after.len() implies after[i].0 < after[j].0 by {
                    let a = if i < cut { i } else { i - 1 };
                    let b = if j < cut { j } else { j - 1 };
                    if i == cut {
                        assert(after[j] == before[b]);
                        if b > cut {
                            assert(before[cut].0 < before[b].0);
                        }
                    } else if j == cut {
                        assert(after[i] == before[a]);
                    } else {
                        assert(after[i] == before[a] && after[j] == before[b]);
                    }
                };
            }
        }

        assert(bundle_source_position(before, number, index as int));
        assert(parts@ == bundle_source_insert_at(before, number, entry.1, index as int));
        lemma_numbered_insert_sorted(before, number, entry.1, index as int, parts@);
        assert(numbered_source_insert_rule(before, number, entry.1, parts@));
    }
}

// Rule — Refuse any malformed numbered name and order the actual sources by part number.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures numbered_bundle_sources_rule(names@, result),
))]
pub fn numbered_bundle_sources(names: &[String]) -> Option<Vec<(u64, String)>> {
    let mut parts = Vec::new();
    let mut index = 0;
    let prefix: &[u8] = &[
        b'C', b'H', b'R', b'O', b'N', b'O', b'_', b'F', b'E', b'A', b'T', b'U',
        b'R', b'E', b'_', b'S', b'W', b'I', b'T', b'C', b'H', b'E', b'S', b'_',
    ];
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(prefix@ =~= seq![67u8, 72, 82, 79, 78, 79, 95, 70, 69, 65, 84, 85, 82, 69, 95,
            83, 87, 73, 84, 67, 72, 69, 83, 95]);
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= names.len(),
            numbered_sources_sorted(parts@), prefix@ == seq![67u8, 72, 82, 79, 78, 79, 95,
                70, 69, 65, 84, 85, 82, 69, 95, 83, 87, 73, 84, 67, 72, 69, 83, 95],
            bundle_source_shape(parts@) == bundle_source_shape(folded_bundle_sources(names@.take(index as int))),
            forall|i: int| 0 <= i < index ==> !bundle_source_invalid(#[trigger] names@[i]),
        decreases names.len() - index,
    ))]
    while index < names.len() {
        let name = names[index].as_str();
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! {
            let ghost before = parts@;
            let ghost seen = names@.take(index as int + 1);
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(seen.drop_last() =~= names@.take(index as int));
            assert(seen.last() == names@[index as int]);
        }
        match numbered_name(name.as_bytes(), prefix) {
            NumberedName::Unrelated => {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    assert(!bundle_name_prefixed(names@[index as int]));
                    assert(bundle_source_number(seen.last()) is None);
                    assert(folded_bundle_sources(seen) == folded_bundle_sources(seen.drop_last()));
                }
            }
            NumberedName::Invalid => {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! { assert(bundle_source_invalid(names@[index as int])); }
                return None;
            }
            NumberedName::Part(number) => {
                let source = name.to_owned();
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof_decl! { let ghost entry = source; }
                insert_numbered_source(&mut parts, number, source);
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    proof fn lemma_bundle_source_position_unique(
                        parts: Seq<(u64, String)>, number: u64, first: int, second: int,
                    )
                        requires bundle_source_position(parts, number, first), bundle_source_position(parts, number, second),
                        ensures first == second,
                    {
                        if first < second { assert(parts[first].0 >= number && parts[first].0 < number); }
                        if second < first { assert(parts[second].0 >= number && parts[second].0 < number); }
                    }

                    proof fn lemma_bundle_source_fold_append(
                        seen: Seq<String>, before: Seq<(u64, String)>, after: Seq<(u64, String)>,
                        number: u64, source: String,
                    )
                        requires seen.len() > 0, source@ == seen.last()@,
                            bundle_source_number(seen.last()) == Some(number),
                            numbered_source_insert_rule(before, number, source, after),
                            bundle_source_shape(before) == bundle_source_shape(folded_bundle_sources(seen.drop_last())),
                        ensures bundle_source_shape(after) == bundle_source_shape(folded_bundle_sources(seen)),
                    {
                        let prior = folded_bundle_sources(seen.drop_last());
                        let cut = choose|i: int| #[trigger] bundle_source_position(before, number, i)
                            && after == bundle_source_insert_at(before, number, source, i);
                        let original_view = bundle_source_shape(before);
                        let prior_view = bundle_source_shape(prior);
                        assert(original_view.len() == before.len() && prior_view.len() == prior.len());
                        assert(prior.len() == before.len());
                        assert forall|i: int| 0 <= i < before.len()
                            implies (#[trigger] before[i]).0 == (#[trigger] prior[i]).0
                                && before[i].1@ == prior[i].1@ by {
                            assert(original_view[i] == (before[i].0, before[i].1@));
                            assert(prior_view[i] == (prior[i].0, prior[i].1@));
                        };
                        assert(bundle_source_position(prior, number, cut)) by {
                            assert forall|j: int| 0 <= j < cut implies (#[trigger] prior[j]).0 < number by {
                                assert(prior[j].0 == before[j].0);
                            };
                            if cut < prior.len() { assert(prior[cut].0 == before[cut].0); }
                        };
                        let actual = choose|i: int| #[trigger] bundle_source_position(prior, number, i);
                        lemma_bundle_source_position_unique(prior, number, cut, actual);
                        let expected = bundle_source_insert_at(prior, number, seen.last(), cut);
                        assert(folded_bundle_sources(seen) == expected);
                        if cut < before.len() && before[cut].0 == number {
                            assert(prior[cut].0 == before[cut].0);
                        } else {
                            before.insert_ensures(cut, (number, source));
                            prior.insert_ensures(cut, (number, seen.last()));
                            if cut < before.len() { assert(prior[cut].0 == before[cut].0); }
                        }
                        assert(bundle_source_shape(after) =~= bundle_source_shape(expected)) by {
                            assert(after.len() == expected.len());
                            assert forall|j: int| 0 <= j < after.len()
                                implies (#[trigger] after[j]).0 == (#[trigger] expected[j]).0
                                    && after[j].1@ == expected[j].1@ by {
                                if j != cut {
                                    let original = if after.len() == before.len() || j < cut { j } else { j - 1 };
                                    assert(after[j] == before[original] && expected[j] == prior[original]);
                                } else {
                                    assert(after[j] == (number, source) && expected[j] == (number, seen.last()));
                                }
                            };
                        };
                    }

                    assert(bundle_source_number(seen.last()) == Some(number));
                    lemma_bundle_source_fold_append(seen, before, parts@, number, entry);
                }
            }
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(names@.take(index as int) =~= names@); }
    Some(parts)
}

// Rule — A retired switch cannot supply the bundle fallback.
#[cfg_attr(verus_keep_ghost, verus_spec(value => ensures bundle_retired_lookup_rule(key, retired@, bundled, value)))]
pub fn bundle_retired_lookup<'a>(
    key: &str,
    retired: &[&str],
    bundled: Option<&'a str>,
) -> Option<&'a str> {
    if contains_switch_name(key, retired) { None } else { bundled }
}

// Rule — Query standalone conflicts only for entries from numbered parts.
#[cfg_attr(verus_keep_ghost, verus_spec(numbered =>
    ensures bundle_standalone_source_rule(source, numbered),
))]
pub fn bundle_standalone_source(source: &str) -> Option<&str> {
    if standalone_conflicts(source != "CHRONO_FEATURE_SWITCHES", true) {
        Some(source)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BundleSuffix {
    End,
    Invalid,
    AfterComma(usize),
}

// Rule — Skip leading Unicode whitespace, then consume exactly one comma or reach the end.
#[allow(clippy::while_let_loop, reason = "Verus needs an explicit exhaustion witness")]
#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures bundle_suffix_rule(raw, plan),
))]
pub fn bundle_suffix(raw: &str) -> BundleSuffix {
    let mut chars = raw.chars();
    let mut offset = 0;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! {
        let ghost bytes = raw.spec_bytes();
        let ghost mut index = 0int;
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant 0 <= index <= raw@.len(), offset as int <= bytes.len(), bytes == raw.spec_bytes(),
            chars.remaining() == raw@.skip(index),
            bundle_json_whitespace(raw@, index),
            offset as int + vstd::utf8::encode_utf8(chars.remaining()).len() == raw.spec_bytes().len(),
            offset as int == vstd::utf8::encode_utf8(raw@.take(index)).len(),
        decreases chars.remaining().len(),
    ))]
    loop {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! { let ghost prior = chars.remaining(); }
        let Some(ch) = chars.next() else {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(prior.len() == 0);
                assert(index == raw@.len());
            }
            return BundleSuffix::End;
        };
        let width = ch.len_utf8();
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(ch == raw@[index]);
            assert(chars.remaining() =~= raw@.skip(index + 1));
            assert(prior.drop_first() =~= chars.remaining());
            reveal_with_fuel(vstd::utf8::encode_utf8, 2);
            assert(vstd::utf8::encode_utf8(prior).len() == width + vstd::utf8::encode_utf8(chars.remaining()).len());
            assert(offset as int + width <= raw.spec_bytes().len());
            assert(raw.spec_bytes().len() == bytes.len());
        }
        if !ch.is_whitespace() {
            return if ch == ',' {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! { assert(width == 1); }
                BundleSuffix::AfterComma(offset + width)
            } else {
                BundleSuffix::Invalid
            };
        }
        offset += width;
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(raw@.take(index + 1) =~= raw@.take(index).push(ch));
            vstd::utf8::encode_utf8_push(raw@.take(index), ch);
            index = index + 1;
        }
    }
}

// Rule — Split the entry around its first legal equals sign and consume exactly that byte.
#[cfg_attr(verus_keep_ghost, verus_spec(fields =>
    ensures bundle_pair_fields_rule(entry, fields),
))]
pub fn bundle_pair_fields(entry: &str) -> Option<(&str, &str)> {
    let cut = crate::feature_validation::pair_separator(entry.as_bytes())?;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        vstd::utf8::encode_utf8_valid_utf8(entry@);
        vstd::utf8::is_char_boundary_iff_not_is_continuation_byte(entry.spec_bytes(), cut as int);
    }
    let (name, equal_and_value) = entry.split_at(cut);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(equal_and_value.spec_bytes()[0] == 61u8);
        vstd::utf8::encode_utf8_valid_utf8(equal_and_value@);
        assert(vstd::utf8::length_of_first_scalar(equal_and_value.spec_bytes()) == 1);
        reveal_with_fuel(vstd::utf8::is_char_boundary, 2);
    }
    let (_, value) = equal_and_value.split_at(1);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(value.spec_bytes() =~= entry.spec_bytes().skip(cut as int + 1));
    }
    Some((name, value))
}

// Rule — Parse the first comma-separated boolean and retain the exact next entry.
#[cfg_attr(verus_keep_ghost, verus_spec(parsed =>
    ensures bundle_boolean_rule(raw, parsed),
))]
pub fn bundle_boolean(raw: &str) -> Option<(String, Option<&str>)> {
    let (field, remaining) = bundle_boolean_fields(raw);
    let trimmed = crate::config_list_decision::config_nonblank(field);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! {
        let ghost observed = match &trimmed {
            Some(value) => Some(value@),
            None => None,
        };
    }
    if let Some(trimmed) = trimmed {
        if crate::feature_validation::strict_switch(Some(trimmed.as_str()), false).is_some() {
            return Some((trimmed, remaining));
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { assert(observed == Some(trimmed@)); }
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        use crate::config_list_decision::{config_whitespace, trimmed_config_text};

        proof fn lemma_trimmed_config_text_unique(
            raw: Seq<char>, observed: Option<Seq<char>>, expected: Option<Seq<char>>,
        )
            requires trimmed_config_text(raw, observed), trimmed_config_text(raw, expected),
            ensures observed == expected,
        {
            match (observed, expected) {
                (None, None) => {},
                (Some(a), None) | (None, Some(a)) => {
                    let (low, high) = choose|low: int, high: int| #![trigger raw.subrange(low, high)]
                        0 <= low < high <= raw.len() && config_whitespace(raw, 0, low)
                        && config_whitespace(raw, high, raw.len() as int)
                        && !raw[low].is_whitespace() && !raw[high - 1].is_whitespace()
                        && a == raw.subrange(low, high);
                    assert(raw[low].is_whitespace());
                },
                (Some(a), Some(b)) => {
                    let (lo_a, hi_a) = choose|lo: int, hi: int| #![trigger raw.subrange(lo, hi)]
                        0 <= lo < hi <= raw.len() && config_whitespace(raw, 0, lo)
                        && config_whitespace(raw, hi, raw.len() as int)
                        && !raw[lo].is_whitespace() && !raw[hi - 1].is_whitespace()
                        && a == raw.subrange(lo, hi);
                    let (lo_b, hi_b) = choose|lo: int, hi: int| #![trigger raw.subrange(lo, hi)]
                        0 <= lo < hi <= raw.len() && config_whitespace(raw, 0, lo)
                        && config_whitespace(raw, hi, raw.len() as int)
                        && !raw[lo].is_whitespace() && !raw[hi - 1].is_whitespace()
                        && b == raw.subrange(lo, hi);
                    if lo_a < lo_b { assert(raw[lo_a].is_whitespace()); }
                    if lo_b < lo_a { assert(raw[lo_b].is_whitespace()); }
                    if hi_a < hi_b { assert(raw[hi_b - 1].is_whitespace()); }
                    if hi_b < hi_a { assert(raw[hi_a - 1].is_whitespace()); }
                },
            }
        }

        proof fn lemma_bundle_boolean_unrecognized(field: &str, trimmed: Option<Seq<char>>)
            requires crate::config_list_decision::trimmed_config_text(field@, trimmed),
                trimmed != Some("true"@), trimmed != Some("false"@),
            ensures !crate::config_list_decision::trimmed_config_text(field@, Some("true"@)),
                !crate::config_list_decision::trimmed_config_text(field@, Some("false"@)),
        {
            use crate::config_list_decision::trimmed_config_text;
            if trimmed_config_text(field@, Some("true"@)) {
                lemma_trimmed_config_text_unique(field@, trimmed, Some("true"@));
            }
            if trimmed_config_text(field@, Some("false"@)) {
                lemma_trimmed_config_text_unique(field@, trimmed, Some("false"@));
            }
        }

        lemma_bundle_boolean_unrecognized(field, observed);
    }
    None
}

// Rule — Return the fields on either side of the first comma, or the whole value if absent.
#[cfg_attr(verus_keep_ghost, verus_spec(fields =>
    ensures bundle_boolean_fields_rule(raw, fields),
))]
pub fn bundle_boolean_fields(raw: &str) -> (&str, Option<&str>) {
    let mut index = 0;
    let bytes = raw.as_bytes();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= bytes.len(), bytes@ == raw.spec_bytes(),
            forall|i: int| 0 <= i < index ==> #[trigger] bytes@[i] != 44,
        decreases bytes.len() - index,
    ))]
    while index < bytes.len() {
        if bytes[index] == b',' {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                vstd::utf8::encode_utf8_valid_utf8(raw@);
                vstd::utf8::is_char_boundary_iff_not_is_continuation_byte(raw.spec_bytes(), index as int);
            }
            let (value, comma_and_tail) = raw.split_at(index);
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(comma_and_tail.spec_bytes()[0] == 44u8);
                vstd::utf8::encode_utf8_valid_utf8(comma_and_tail@);
                assert(vstd::utf8::length_of_first_scalar(comma_and_tail.spec_bytes()) == 1);
                reveal_with_fuel(vstd::utf8::is_char_boundary, 2);
            }
            let (_, tail) = comma_and_tail.split_at(1);
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { assert(tail.spec_bytes() =~= raw.spec_bytes().skip(index as int + 1)); }
            return (value, Some(tail));
        }
        index += 1;
    }
    (raw, None)
}

// Rule — Select the value grammar for the exact key, with text taking precedence.
#[cfg_attr(verus_keep_ghost, verus_spec(kind =>
    ensures bundle_key_rule(name, text@, supported@, retired@, kind),
))]
pub fn bundle_key_kind(
    name: &str,
    text: &[&str],
    supported: &[&str],
    retired: &[&str],
) -> crate::startup_gate_decision::BundleSettingKind {
    crate::startup_gate_decision::bundle_setting_kind(
        contains_switch_name(name, text),
        contains_switch_name(name, supported),
        contains_switch_name(name, retired),
    )
}

// Rule — Bind refusal precedence to the actual key kind, decoded value and map read.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures bundle_entry_value_rule(kind, parsed, previous, result),
))]
pub fn bundle_entry_value<'a>(
    kind: crate::startup_gate_decision::BundleSettingKind,
    parsed: Option<(String, Option<&'a str>)>,
    previous: Option<&str>,
) -> Result<(String, Option<&'a str>), crate::feature_validation::EntryRefusal> {
    use crate::feature_validation::{entry_refusal, EntryRefusal};
    use crate::startup_gate_decision::BundleSettingKind;
    let string_setting = matches!(kind, BundleSettingKind::String);
    let boolean_setting = matches!(kind, BundleSettingKind::Boolean | BundleSettingKind::Retired);
    if let Some(refusal) = entry_refusal(
        string_setting, boolean_setting, parsed.is_some(), previous.is_some(),
    ) {
        return Err(refusal);
    }
    match parsed {
        Some(entry) => Ok(entry),
        None => Err(EntryRefusal::Unsupported),
    }
}

// Rule — The base bundle has a 16 KiB byte limit and numbered parts have 4 KiB.
#[cfg_attr(verus_keep_ghost, verus_spec(limit =>
    ensures bundle_source_limit_rule(source, limit),
))]
pub fn bundle_source_limit(source: &str) -> usize {
    if bundle_standalone_source(source).is_none() {
        16 * 1024
    } else {
        4 * 1024
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BundleInput {
    Oversized,
    Empty,
    Parse(String),
}

// Rule — Apply the byte limit first, then admit only the exact trimmed input.
#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures bundle_input_rule(raw, limit, plan),
))]
pub fn bundle_input(raw: &str, limit: usize) -> BundleInput {
    let bytes = raw.as_bytes();
    if let crate::feature_validation::BundleStart::Oversized = bundle_start(bytes.len(), limit, false) {
        return BundleInput::Oversized;
    }
    match crate::config_list_decision::config_nonblank(raw) {
        Some(text) => BundleInput::Parse(text),
        None => BundleInput::Empty,
    }
}

// Rule — Number parsed entries from one, refusing impossible counter overflow.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures bundle_entry_number_rule(previous, next)))]
pub fn bundle_entry_number(previous: usize) -> Option<usize> {
    previous.checked_add(1)
}

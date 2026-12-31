verus! {

pub open spec fn numbered_name_rule(name: Seq<u8>, prefix: Seq<u8>, part: NumberedName) -> bool {
    let has_prefix = crate::access_config_decision::starts_with_bytes(name, prefix);
    let suffix = name.skip(prefix.len() as int);
    match part {
        NumberedName::Unrelated => !has_prefix,
        NumberedName::Invalid => has_prefix && crate::bundle_part::bundle_part_rule(suffix, None),
        NumberedName::Part(number) => has_prefix && crate::bundle_part::bundle_part_rule(suffix, Some(number)),
    }
}

pub open spec fn numbered_sources_sorted(parts: Seq<(u64, String)>) -> bool {
    forall|i: int, j: int| #![trigger parts[i], parts[j]]
        0 <= i < j < parts.len() ==> parts[i].0 < parts[j].0
}

pub open spec fn numbered_source_insert_rule(
    before: Seq<(u64, String)>, number: u64, name: String, after: Seq<(u64, String)>,
) -> bool {
    numbered_sources_sorted(after) && exists|cut: int| #[trigger] bundle_source_position(before, number, cut)
        && after == bundle_source_insert_at(before, number, name, cut)
}

pub open spec fn bundle_name_prefixed(name: String) -> bool {
    crate::access_config_decision::starts_with_bytes(
        vstd::utf8::encode_utf8(name@),
        seq![67u8, 72, 82, 79, 78, 79, 95, 70, 69, 65, 84, 85, 82, 69, 95,
            83, 87, 73, 84, 67, 72, 69, 83, 95],
    )
}

pub open spec fn bundle_source_invalid(name: String) -> bool {
    let suffix = vstd::utf8::encode_utf8(name@).skip(24);
    bundle_name_prefixed(name) && crate::bundle_part::bundle_part_rule(suffix, None)
}

pub open spec fn bundle_source_number(name: String) -> Option<u64> {
    let suffix = vstd::utf8::encode_utf8(name@).skip(24);
    let number = crate::bundle_part::part_value(suffix, suffix.len() as int) as u64;
    if bundle_name_prefixed(name) && crate::bundle_part::bundle_part_rule(suffix, Some(number)) {
        Some(number)
    } else {
        None
    }
}

pub open spec fn bundle_source_position(parts: Seq<(u64, String)>, number: u64, cut: int) -> bool {
    0 <= cut <= parts.len()
        && (forall|i: int| 0 <= i < cut ==> (#[trigger] parts[i]).0 < number)
        && (cut == parts.len() || parts[cut].0 >= number)
}

pub open spec fn bundle_source_insert_at(
    parts: Seq<(u64, String)>, number: u64, name: String, cut: int,
) -> Seq<(u64, String)> {
    if cut < parts.len() && parts[cut].0 == number {
        parts.update(cut, (number, name))
    } else {
        parts.insert(cut, (number, name))
    }
}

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

pub open spec fn folded_bundle_sources(seen: Seq<String>) -> Seq<(u64, String)>
    decreases seen.len(),
{
    if seen.len() == 0 {
        Seq::empty()
    } else {
        let parts = folded_bundle_sources(seen.drop_last());
        let name = seen.last();
        match bundle_source_number(name) {
            None => parts,
            Some(number) => {
                let cut = choose|cut: int| #[trigger] bundle_source_position(parts, number, cut);
                bundle_source_insert_at(parts, number, name, cut)
            },
        }
    }
}

pub open spec fn bundle_source_shape(parts: Seq<(u64, String)>) -> Seq<(u64, Seq<char>)> {
    parts.map_values(|entry: (u64, String)| (entry.0, entry.1@))
}

pub open spec fn numbered_bundle_sources_rule(
    names: Seq<String>, result: Option<Vec<(u64, String)>>,
) -> bool {
    match result {
        None => exists|i: int| 0 <= i < names.len() && bundle_source_invalid(#[trigger] names[i]),
        Some(sources) => numbered_sources_sorted(sources@)
            && (forall|i: int| 0 <= i < names.len() ==> !bundle_source_invalid(#[trigger] names[i]))
            && bundle_source_shape(sources@) == bundle_source_shape(folded_bundle_sources(names)),
    }
}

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

pub open spec fn bundle_retired_lookup_rule(key: &str, retired: Seq<&str>, bundled: Option<&str>, value: Option<&str>) -> bool {
    let removed = exists|i: int| 0 <= i < retired.len() && (#[trigger] retired[i])@ == key@;
    value == if removed { None } else { bundled }
}

pub open spec fn bundle_standalone_source_rule(source: &str, numbered: Option<&str>) -> bool {
    match numbered {
        None => source@ == "CHRONO_FEATURE_SWITCHES"@,
        Some(name) => source@ != "CHRONO_FEATURE_SWITCHES"@ && name@ == source@,
    }
}

pub open spec fn bundle_json_whitespace(text: Seq<char>, count: int) -> bool {
    forall|i: int| 0 <= i < count ==> (#[trigger] text[i]).is_whitespace()
}

pub open spec fn bundle_suffix_rule(raw: &str, plan: BundleSuffix) -> bool {
    match plan {
        BundleSuffix::End => bundle_json_whitespace(raw@, raw@.len() as int),
        BundleSuffix::Invalid => exists|i: int| #![trigger raw@[i]]
            0 <= i < raw@.len() && bundle_json_whitespace(raw@, i)
            && !raw@[i].is_whitespace() && raw@[i] != ',',
        BundleSuffix::AfterComma(bytes) => exists|i: int| #![trigger raw@[i]]
            0 <= i < raw@.len() && bundle_json_whitespace(raw@, i)
            && raw@[i] == ',' && bytes as int == vstd::utf8::encode_utf8(raw@.take(i)).len() + 1,
    }
}

pub open spec fn bundle_pair_fields_rule(entry: &str, fields: Option<(&str, &str)>) -> bool {
    let bytes = vstd::utf8::encode_utf8(entry@);
    match fields {
        None => forall|i: int| 0 <= i < bytes.len() && (#[trigger] bytes[i]) == 61
            ==> !crate::feature_validation::pair_at(bytes, i),
        Some((name, value)) => {
            let cut = vstd::utf8::encode_utf8(name@).len() as int;
            crate::feature_validation::pair_at(bytes, cut)
                && vstd::utf8::encode_utf8(name@) == bytes.take(cut)
                && vstd::utf8::encode_utf8(value@) == bytes.skip(cut + 1)
        },
    }
}

proof fn lemma_bundle_ascii_boundary(entry: &str, cut: int, ascii: u8)
    requires ascii < 128, 0 <= cut < vstd::utf8::encode_utf8(entry@).len(),
        vstd::utf8::encode_utf8(entry@)[cut] == ascii,
    ensures vstd::utf8::is_char_boundary(vstd::utf8::encode_utf8(entry@), cut),
{
    let bytes = vstd::utf8::encode_utf8(entry@);
    vstd::utf8::encode_utf8_valid_utf8(entry@);
    vstd::utf8::is_char_boundary_iff_not_is_continuation_byte(bytes, cut);
}

pub open spec fn bundle_boolean_fields_rule(raw: &str, fields: (&str, Option<&str>)) -> bool {
    use vstd::utf8::encode_utf8;
    let bytes = encode_utf8(raw@);
    let field = encode_utf8(fields.0@);
    let cut = field.len() as int;
    match fields.1 {
        None => field == bytes && !bytes.contains(44),
        Some(tail) => cut < bytes.len() && bytes[cut] == 44
            && field == bytes.take(cut) && !field.contains(44)
            && encode_utf8(tail@) == bytes.skip(cut + 1),
    }
}

pub open spec fn bundle_boolean_rule(raw: &str, parsed: Option<(String, Option<&str>)>) -> bool {
    exists|field: &str, remaining: Option<&str>| #[trigger] bundle_boolean_fields_rule(raw, (field, remaining))
        && match parsed {
            Some((value, next)) => next == remaining
                && crate::config_list_decision::config_nonblank_rule(field, Some(value))
                && (value@ == "true"@ || value@ == "false"@),
            None => !crate::config_list_decision::trimmed_config_text(field@, Some("true"@))
                && !crate::config_list_decision::trimmed_config_text(field@, Some("false"@)),
        }
}

proof fn lemma_bundle_boolean_unrecognized(field: &str, trimmed: Option<Seq<char>>)
    requires crate::config_list_decision::trimmed_config_text(field@, trimmed),
        trimmed != Some("true"@), trimmed != Some("false"@),
    ensures !crate::config_list_decision::trimmed_config_text(field@, Some("true"@)),
        !crate::config_list_decision::trimmed_config_text(field@, Some("false"@)),
{
    use crate::config_list_decision::{lemma_trimmed_config_text_unique, trimmed_config_text};
    if trimmed_config_text(field@, Some("true"@)) {
        lemma_trimmed_config_text_unique(field@, trimmed, Some("true"@));
    }
    if trimmed_config_text(field@, Some("false"@)) {
        lemma_trimmed_config_text_unique(field@, trimmed, Some("false"@));
    }
}

pub open spec fn bundle_key_rule(
    name: &str, text: Seq<&str>, supported: Seq<&str>, retired: Seq<&str>,
    kind: crate::startup_gate_decision::BundleSettingKind,
) -> bool {
    use crate::startup_gate_decision::BundleSettingKind;
    let is_text = exists|i: int| 0 <= i < text.len() && (#[trigger] text[i])@ == name@;
    let is_supported = exists|i: int| 0 <= i < supported.len() && (#[trigger] supported[i])@ == name@;
    let is_retired = exists|i: int| 0 <= i < retired.len() && (#[trigger] retired[i])@ == name@;
    match kind {
        BundleSettingKind::String => is_text,
        BundleSettingKind::Boolean => !is_text && is_supported,
        BundleSettingKind::Retired => !is_text && !is_supported && is_retired,
        BundleSettingKind::Unsupported => !is_text && !is_supported && !is_retired,
    }
}

pub open spec fn bundle_entry_value_rule<'a>(
    kind: crate::startup_gate_decision::BundleSettingKind,
    parsed: Option<(String, Option<&'a str>)>,
    previous: Option<&str>,
    result: Result<(String, Option<&'a str>), crate::feature_validation::EntryRefusal>,
) -> bool {
    use crate::feature_validation::EntryRefusal;
    use crate::startup_gate_decision::BundleSettingKind;
    match result {
        Ok(entry) => !(kind is Unsupported) && previous is None && parsed == Some(entry),
        Err(EntryRefusal::Unsupported) => kind is Unsupported,
        Err(EntryRefusal::JsonString) => kind is String && parsed is None,
        Err(EntryRefusal::Boolean) => (kind is Boolean || kind is Retired) && parsed is None,
        Err(EntryRefusal::Duplicate) => !(kind is Unsupported) && parsed is Some && previous is Some,
    }
}

pub open spec fn bundle_source_limit_rule(source: &str, limit: usize) -> bool {
    limit == if source@ == "CHRONO_FEATURE_SWITCHES"@ { 16_384usize } else { 4_096usize }
}

pub open spec fn bundle_input_rule(raw: &str, limit: usize, plan: BundleInput) -> bool {
    let bytes = vstd::utf8::encode_utf8(raw@).len();
    match plan {
        BundleInput::Oversized => bytes > limit,
        BundleInput::Empty => bytes <= limit && crate::config_list_decision::config_nonblank_rule(raw, None),
        BundleInput::Parse(text) => bytes <= limit && crate::config_list_decision::config_nonblank_rule(raw, Some(text)),
    }
}

pub open spec fn bundle_entry_number_rule(previous: usize, next: Option<usize>) -> bool {
    match next {
        None => previous == usize::MAX,
        Some(number) => number as int == previous as int + 1,
    }
}
}

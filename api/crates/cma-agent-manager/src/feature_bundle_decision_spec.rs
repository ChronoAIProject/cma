verus! {

use vstd::std_specs::iter::IteratorSpec;
use vstd::string::StringSliceAdditionalSpecFns;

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

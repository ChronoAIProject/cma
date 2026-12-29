verus! {

pub open spec fn bundle_start_rule(
    bytes: usize, max_bytes: usize, trimmed_empty: bool, result: BundleStart,
) -> bool {
    match result {
        BundleStart::Oversized => bytes > max_bytes,
        BundleStart::Empty => bytes <= max_bytes && trimmed_empty,
        BundleStart::Parse => bytes <= max_bytes && !trimmed_empty,
    }
}

pub open spec fn entry_rule(
    string_setting: bool,
    boolean_setting: bool,
    valid_value: bool,
    repeated: bool,
    result: Option<EntryRefusal>,
) -> bool {
    let supported = string_setting || boolean_setting;
    match result {
        None => supported && valid_value && !repeated,
        Some(EntryRefusal::Unsupported) => !supported,
        Some(EntryRefusal::JsonString) => string_setting && !valid_value,
        Some(EntryRefusal::Boolean) => !string_setting && boolean_setting && !valid_value,
        Some(EntryRefusal::Duplicate) => supported && valid_value && repeated,
    }
}

}

verus! {

pub open spec fn clean_origin(parts: &OriginParts<'_>) -> bool {
    parts.host_present && parts.username_empty && !parts.password_present
        && !parts.query_present && !parts.fragment_present
}

pub open spec fn http_origin_rule(parts: &OriginParts<'_>, valid: bool) -> bool {
    valid == (clean_origin(parts) && (parts.scheme@ == "http"@ || parts.scheme@ == "https"@)
        && (parts.path@.len() == 0 || parts.path@ == "/"@))
}

pub open spec fn canonical_https_origin_rule(
    parts: &OriginParts<'_>, raw: &str, serialized: &str, valid: bool,
) -> bool {
    valid == (raw@ == serialized@ && raw.len() <= 2048 && clean_origin(parts)
        && parts.scheme@ == "https"@ && parts.path@ == "/"@)
}

pub open spec fn byte_prefix_rule(bytes: Seq<u8>, prefix: Seq<u8>, matches: bool) -> bool {
    matches == starts_with_bytes(bytes, prefix)
}

pub open spec fn starts_with_bytes(bytes: Seq<u8>, prefix: Seq<u8>) -> bool {
    prefix.len() <= bytes.len()
        && (forall|i: int| 0 <= i < prefix.len() ==> #[trigger] bytes[i] == prefix[i])
}

pub open spec fn mongodb_standard_prefix() -> Seq<u8> {
    seq![109u8, 111, 110, 103, 111, 100, 98, 58, 47, 47]
}

pub open spec fn mongodb_srv_prefix() -> Seq<u8> {
    seq![109u8, 111, 110, 103, 111, 100, 98, 43, 115, 114, 118, 58, 47, 47]
}

pub open spec fn mongodb_scheme_rule(uri: Seq<u8>, valid: bool) -> bool {
    valid == (starts_with_bytes(uri, mongodb_standard_prefix())
        || starts_with_bytes(uri, mongodb_srv_prefix()))
}

pub open spec fn retained_origin_count_rule(count: usize, allowed: bool) -> bool {
    allowed == (count < 5)
}

pub open spec fn access_value_rule(
    values: Seq<String>, key: &str, allow_wildcard: bool, found: bool,
) -> bool {
    found == (exists|i: int| 0 <= i < values.len()
        && ((#[trigger] values[i])@ == key@ || (allow_wildcard && values[i]@ == "*"@)))
}

pub open spec fn access_migration_bounds_rule(revision: u64, agents: usize, allowed: bool) -> bool {
    allowed == (2 <= revision as int <= i64::MAX as int && 1 <= agents <= 64)
}

pub open spec fn access_wildcard_rule(values: Seq<String>, all: bool) -> bool {
    all == (values.len() == 1 && values[0]@ == "*"@)
}

pub open spec fn access_hex(byte: u8) -> bool {
    48 <= byte <= 57 || 97 <= byte <= 102
}

pub open spec fn exact_access_agent_id(value: Seq<u8>) -> bool {
    value.len() == 36 && value[0] == 97 && value[1] == 103
        && value[2] == 116 && value[3] == 95
        && (forall|i: int| 4 <= i < value.len() ==> access_hex(#[trigger] value[i]))
}

pub open spec fn access_agent_id_rule(value: Seq<u8>, valid: bool) -> bool {
    valid == exact_access_agent_id(value)
}

pub open spec fn access_agent_ids_rule(values: Seq<String>, valid: bool) -> bool {
    valid == (forall|i: int| 0 <= i < values.len() ==>
        exact_access_agent_id(vstd::utf8::encode_utf8((#[trigger] values[i])@)))
}

}

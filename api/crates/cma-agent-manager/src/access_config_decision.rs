//! Scope and origin rules for configured retained access.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("access_config_decision_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct OriginParts<'a> {
    pub scheme: &'a str,
    pub path: &'a str,
    pub host_present: bool,
    pub username_empty: bool,
    pub password_present: bool,
    pub query_present: bool,
    pub fragment_present: bool,
}

// Rule — An HTTP(S) origin has a host and no credentials, query, fragment, or non-root path.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures http_origin_rule(parts, valid)))]
pub fn http_origin_valid(parts: &OriginParts<'_>) -> bool {
    (parts.scheme == "http" || parts.scheme == "https")
        && (parts.path.is_empty() || parts.path == "/")
        && parts.host_present
        && parts.username_empty
        && !parts.password_present
        && !parts.query_present
        && !parts.fragment_present
}

// Rule — A retained origin must be the exact serialization of an absolute HTTPS origin within 2048 bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures canonical_https_origin_rule(parts, raw, serialized, valid),
))]
pub fn canonical_https_origin_valid(parts: &OriginParts<'_>, raw: &str, serialized: &str) -> bool {
    raw.len() <= 2_048
        && parts.scheme == "https"
        && parts.path == "/"
        && parts.host_present
        && parts.username_empty
        && !parts.password_present
        && !parts.query_present
        && !parts.fragment_present
        && raw == serialized
}

// Rule — Match exact bytes at the beginning, including an empty prefix.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures byte_prefix_rule(bytes@, prefix@, matches)))]
pub fn has_byte_prefix(bytes: &[u8], prefix: &[u8]) -> bool {
    if bytes.len() < prefix.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= prefix.len() <= bytes.len(),
            forall|i: int| 0 <= i < index ==> #[trigger] bytes@[i] == prefix@[i],
        decreases prefix.len() - index
    ))]
    while index < prefix.len() {
        if bytes[index] != prefix[index] {
            return false;
        }
        index += 1;
    }
    true
}

// MongoDB Manual, Connection String Formats: standard mongodb:// and SRV mongodb+srv://.
// Rule — Permit the two MongoDB connection string prefixes.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures mongodb_scheme_rule(uri@, valid)))]
#[allow(
    clippy::byte_char_slices,
    reason = "Verus proves the exact prefix bytes from explicit array literals"
)]
pub fn mongodb_scheme_valid(uri: &[u8]) -> bool {
    let standard: &[u8] = &[b'm', b'o', b'n', b'g', b'o', b'd', b'b', b':', b'/', b'/'];
    let srv: &[u8] = &[
        b'm', b'o', b'n', b'g', b'o', b'd', b'b', b'+', b's', b'r', b'v', b':', b'/', b'/',
    ];
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(standard@ =~= mongodb_standard_prefix());
        assert(srv@ =~= mongodb_srv_prefix());
    }
    has_byte_prefix(uri, standard) || has_byte_prefix(uri, srv)
}

// Rule — Admit up to four distinct retained origins after normalization and deduplication.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures retained_origin_count_rule(count, allowed)))]
pub fn retained_origin_count_allowed(count: usize) -> bool {
    count <= 4
}

// Rule — Match the exact stored value and allow a wildcard only when the caller enables it.
#[cfg_attr(verus_keep_ghost, verus_spec(found =>
    ensures access_value_rule(values@, key, allow_wildcard, found),
))]
pub fn contains_access_value(values: &[String], key: &str, allow_wildcard: bool) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= values.len(),
            forall|i: int| 0 <= i < index
                ==> (#[trigger] values@[i])@ != key@
                    && (!allow_wildcard || values@[i]@ != "*"@),
        decreases values.len() - index
    ))]
    while index < values.len() {
        let value = values[index].as_str();
        if value == key || (allow_wildcard && value == "*") {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert((values@[index as int])@ == key@ || (allow_wildcard && values@[index as int]@ == "*"@));
            }
            return true;
        }
        index += 1;
    }
    false
}

// Rule — Validate the retained migration revision and the original list size before deduplication.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures access_migration_bounds_rule(revision, agents, allowed)))]
pub fn access_migration_bounds(revision: u64, agents: usize) -> bool {
    revision >= 2 && revision <= i64::MAX as u64 && matches!(agents, 1..=64)
}

// Rule — A wildcard is valid only when it is the sole entry.
#[cfg_attr(verus_keep_ghost, verus_spec(all => ensures access_wildcard_rule(values@, all)))]
pub fn access_wildcard_is_lone(values: &[String]) -> bool {
    values.len() == 1 && values[0].as_str() == "*"
}

// Rule — An Agent selector consists of the agt_ prefix and 32 lowercase hexadecimal bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures access_agent_id_rule(value@, valid)))]
pub fn valid_access_agent_id(value: &[u8]) -> bool {
    if value.len() != 36
        || value[0] != b'a'
        || value[1] != b'g'
        || value[2] != b't'
        || value[3] != b'_'
    {
        return false;
    }
    let mut index = 4;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant value.len() == 36, 4 <= index <= 36,
            value@[0] == 97, value@[1] == 103, value@[2] == 116, value@[3] == 95,
            forall|i: int| 4 <= i < index ==> access_hex(#[trigger] value@[i]),
        decreases 36 - index
    ))]
    while index < 36 {
        if !matches!(value[index], b'0'..=b'9' | b'a'..=b'f') {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — Every selector in an exact Agent list must have the canonical ID grammar.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures access_agent_ids_rule(values@, valid)))]
pub fn all_access_agent_ids_valid(values: &[String]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= values.len(),
            forall|i: int| 0 <= i < index
                ==> exact_access_agent_id(vstd::utf8::encode_utf8((#[trigger] values@[i])@)),
        decreases values.len() - index
    ))]
    while index < values.len() {
        let value: &str = &values[index];
        let bytes = value.as_bytes();
        if bytes.len() != 36 || !valid_access_agent_id(bytes) {
            return false;
        }
        index += 1;
    }
    true
}

//! Decisions made before formatting a primitive or invoking the URL parser.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_ORIGIN: usize = 255;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_ORIGINS: usize = 8;

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures crate::checked_projection::float32_rule(bits, allowed)))]
pub fn finite_f32(bits: u32) -> bool {
    !matches!(bits, 0x7f80_0000..=0x7fff_ffff | 0xff80_0000..=u32::MAX)
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures crate::checked_projection::float64_rule(bits, allowed)))]
pub fn finite_f64(bits: u64) -> bool {
    !matches!(
        bits,
        0x7ff0_0000_0000_0000..=0x7fff_ffff_ffff_ffff | 0xfff0_0000_0000_0000..=u64::MAX
    )
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum Number {
    Signed(i64),
    Unsigned(u64),
    Nanoseconds(u128),
    Float32(u32),
    Float64(u64),
}

/// Select the exact numeric payload for rendering. Non-finite floats have no
/// public projection. Integers and durations keep their full range.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures crate::checked_projection::number_rule(number, result)))]
pub fn accepted_number(number: Number) -> Option<Number> {
    match number {
        Number::Float32(bits) if !finite_f32(bits) => None,
        Number::Float64(bits) if !finite_f64(bits) => None,
        _ => Some(number),
    }
}

/// Missing input supplies the literal null representation. A present input
/// delegates to its typed projector, including a refused projection.
#[cfg_attr(verus_keep_ghost, verus_spec(result => requires crate::checked_projection::optional_available(input, project), ensures crate::checked_projection::optional_rule(input, null, project, result)))]
pub fn project_optional<T, P, F: FnOnce(T) -> Option<P>>(
    input: Option<T>,
    null: P,
    project: F,
) -> Option<P> {
    match input {
        None => Some(null),
        Some(value) => project(value),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures crate::checked_projection::origin_bytes_rule(bytes@, accepted)))]
pub fn valid_origin_bytes(bytes: &[u8]) -> bool {
    if bytes.len() > MAX_ORIGIN {
        return false;
    }

    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            bytes.len() <= 255,
            index <= bytes.len(),
            forall |i: int| 0 <= i < index ==>
                crate::checked_projection::origin_byte(#[trigger] bytes@[i]),
        decreases bytes.len() - index
    ))]
    while index < bytes.len() {
        let byte = bytes[index];
        if byte <= b' ' || byte >= 127 || matches!(byte, b'@' | b'?' | b'#' | b'%' | b'\\' | b'"') {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures crate::checked_projection::origin_count_rule(count, allowed)))]
pub fn origin_count_allowed(count: usize) -> bool {
    count <= MAX_ORIGINS
}

/// Require a nonempty authority and an optional single trailing slash in the
/// original text. The URL parser by itself can normalize paths to the root.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures crate::checked_projection::origin_authority_rule(bytes@, accepted)))]
pub fn valid_origin_authority(bytes: &[u8]) -> bool {
    let length = bytes.len();
    if length == 0 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            length == bytes.len(),
            length > 0,
            index <= length,
            forall |i: int| 0 <= i < index && (#[trigger] bytes@[i]) == b'/' ==>
                0 < i && i + 1 == length,
        decreases length - index
    ))]
    while index < length {
        if bytes[index] == b'/' && (index == 0 || index != length - 1) {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures crate::checked_projection::parsed_origin_rule(scheme_allowed, host_present, credentials_absent, query_and_fragment_absent, root_path, length, allowed)))]
pub fn parsed_origin_allowed(
    scheme_allowed: bool,
    host_present: bool,
    credentials_absent: bool,
    query_and_fragment_absent: bool,
    root_path: bool,
    length: usize,
) -> bool {
    scheme_allowed
        && host_present
        && credentials_absent
        && query_and_fragment_absent
        && root_path
        && length <= MAX_ORIGIN
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ParsedOrigin<'a> {
    pub scheme: &'a str,
    pub host_present: bool,
    pub username: &'a str,
    pub password_present: bool,
    pub query_present: bool,
    pub fragment_present: bool,
    pub path: &'a str,
    pub normalized_len: usize,
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures crate::checked_projection::accepted_origin_rule(original, parsed, accepted),
))]
pub fn retain_origin<'a>(original: &'a str, parsed: ParsedOrigin<'_>) -> Option<&'a str> {
    if parsed_origin_allowed(
        parsed.scheme == "http" || parsed.scheme == "https",
        parsed.host_present,
        parsed.username.is_empty() && !parsed.password_present,
        !parsed.query_present && !parsed.fragment_present,
        parsed.path == "/",
        parsed.normalized_len,
    ) {
        Some(original)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(output =>
    requires crate::checked_projection::origin_parser_available(inputs, parse),
    ensures crate::checked_projection::origin_list_rule(inputs, parse, output),
))]
pub fn project_origin_list<'a, T, P>(
    inputs: &'a [T],
    parse: impl Fn(&'a T) -> Option<P>,
) -> Option<Vec<P>> {
    let count = inputs.len();
    if !origin_count_allowed(count) {
        return None;
    }
    let mut accepted = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= count,
            count == inputs.len(),
            count <= 8,
            crate::checked_projection::origin_parser_available(inputs, parse),
            accepted@.len() == index,
            forall |i: int| 0 <= i < index ==>
                #[trigger] parse.ensures((&inputs@[i],), Some(accepted@[i])),
        decreases count - index,
    ))]
    while index < count {
        let Some(origin) = parse(&inputs[index]) else {
            return None;
        };
        accepted.push(origin);
        index += 1;
    }
    Some(accepted)
}

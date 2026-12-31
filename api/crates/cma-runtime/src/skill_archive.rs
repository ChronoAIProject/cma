//! Warm cache and expanded archive limits for Skill installation.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("skill_archive_spec.rs");

/// Cache publication requires a successful nonlink directory observation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cache_parent_rule(metadata, result)))]
pub fn cache_parent(metadata: Option<(bool, bool)>) -> bool {
    matches!(metadata, Some((true, false)))
}

/// A previously observed destination must be a regular nonlink file.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cache_target_rule(regular, symlink, result)))]
pub fn cache_target(regular: bool, symlink: bool) -> bool {
    regular && !symlink
}

/// A repeat cache request needs every byte of the observed file; failed reads must retry the write.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cache_unchanged_rule(observed, expected, result)))]
pub fn cache_unchanged(observed: Option<&[u8]>, expected: &[u8]) -> bool {
    match observed { Some(bytes) => crate::enforcement::exact_bytes(bytes, expected), None => false }
}

/// A warm archive requires an ordinary nonlink file of at most 64 MiB.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cache_readable_rule(regular, symlink, length, result)))]
pub fn cache_readable(regular: bool, symlink: bool, length: u64) -> bool {
    cache_target(regular, symlink) && length <= 67108864
}

/// Only HTTP success responses may stream a Skill.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures archive_status_rule(status, result)))]
pub fn archive_status(status: u16) -> bool {
    status >= 200 && status < 300
}

/// A missing content length is permitted, an advertised excess is refused before reading.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures archive_advertised_rule(length, result)))]
pub fn archive_advertised(length: Option<u64>) -> bool {
    match length { Some(bytes) => bytes <= 67108864, None => true }
}

/// Require the next buffer length to fit within 64 MiB without overflowing.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures archive_append_rule(stored, chunk, result)))]
pub fn archive_append(stored: usize, chunk: usize) -> bool {
    stored <= 67108864 && chunk <= 67108864 - stored
}

/// A parsed numeric proxy address in network order, or a failed host conversion.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProxyAddress {
    V4(u32),
    V6(u128),
    Unparsed,
}

/// An IPv4 loopback address belongs to 127/8 and the sole IPv6 loopback value is one.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures proxy_host_rule(address, result)))]
pub fn proxy_host(address: ProxyAddress) -> bool {
    match address { ProxyAddress::V4(ip) => ip >= 0x7f000000 && ip <= 0x7fffffff, ProxyAddress::V6(ip) => ip == 1, ProxyAddress::Unparsed => false }
}

/// Accept only a plain HTTP loopback endpoint without credentials, query or fragment.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures proxy_origin_rule(scheme, address, user, password, query, fragment, result)))]
pub fn proxy_origin(scheme: &str, address: ProxyAddress, user: &str, password: Option<&str>, query: Option<&str>, fragment: Option<&str>) -> bool {
    scheme == "http" && proxy_host(address) && user.is_empty() && password.is_none()
        && query.is_none() && fragment.is_none()
}

/// Keep an upstream path only when the entire canonical proxy prefix matches at byte zero.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures archive_route_rule(path, prefix, result)))]
pub fn archive_route(path: &[u8], prefix: &[u8]) -> bool {
    crate::enforcement::bytes_at(path, prefix, 0)
}

/// The central directory may describe at most 4096 entries, including skipped ones.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures central_entries_rule(entries, result)))]
pub fn central_entries(entries: usize) -> bool {
    entries <= 4096
}

/// Reject symbolic links before consulting the enclosed name.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures archive_entry_rule(symlink, result)))]
pub fn archive_entry(symlink: bool) -> bool {
    !symlink
}

/// A zero-length enclosed name is the only path skipped before UTF-8 decoding.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures entry_name_rule(length, result)))]
pub fn entry_name(length: usize) -> bool {
    length != 0
}

/// Charge expanded file lengths through 256 MiB inclusive, refusing overflow and excess.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures expanded_length_rule(prior, size, result)))]
pub fn expanded_length(prior: u64, size: u64) -> Option<u64> {
    if prior <= 268435456 && size <= 268435456 - prior { Some(prior + size) } else { None }
}

/// A request checksum must have exactly 64 ASCII hexadecimal bytes in either case.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures checksum_text_rule(text, result)))]
pub fn checksum_text(text: &[u8]) -> bool {
    if text.len() != 64 {
        return false;
    }
    let mut index = 0usize;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant text@.len() == 64, index <= 64,
            forall|i: int| 0 <= i < index ==> crate::proxy_path::hexadecimal_digit(#[trigger] text@[i]) is Some,
        decreases 64 - index,
    ))]
    while index < 64 {
        if crate::proxy_path::hex_value(text[index]).is_none() {
            return false;
        }
        index += 1;
    }
    true
}

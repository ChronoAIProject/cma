use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn cache_parent_rule(metadata: Option<(bool, bool)>, result: bool) -> bool {
    result <==> (metadata is Some && metadata->Some_0.0 && !metadata->Some_0.1)
}

pub open spec fn cache_target_rule(regular: bool, symlink: bool, result: bool) -> bool {
    result <==> (!(symlink || !regular))
}

pub open spec fn cache_unchanged_rule(observed: Option<&[u8]>, expected: &[u8], result: bool) -> bool {
    result <==> (observed is Some && crate::enforcement::same_bytes(observed->Some_0@, expected@))
}

pub open spec fn cache_readable_rule(regular: bool, symlink: bool, length: u64, result: bool) -> bool {
    result <==> (regular && !symlink && length <= 64 * 1024 * 1024)
}

pub open spec fn archive_status_rule(status: u16, result: bool) -> bool {
    result <==> (200 <= status <= 299)
}

pub open spec fn archive_advertised_rule(length: Option<u64>, result: bool) -> bool {
    result <==> (length is Some ==> length->Some_0 <= 64 * 1024 * 1024)
}

pub open spec fn archive_append_rule(stored: usize, chunk: usize, result: bool) -> bool {
    result <==> (stored as int + chunk <= 64 * 1024 * 1024)
}

pub open spec fn proxy_host_rule(address: ProxyAddress, result: bool) -> bool {
    result <==> (match address { ProxyAddress::V4(ip) => 2130706432 <= ip < 2147483648, ProxyAddress::V6(ip) => ip == 1, ProxyAddress::Unparsed => false })
}

pub open spec fn proxy_origin_rule(scheme: &str, address: ProxyAddress, user: &str, password: Option<&str>, query: Option<&str>, fragment: Option<&str>, result: bool) -> bool {
    result <==> (scheme@ == "http"@ && (match address { ProxyAddress::V4(ip) => 2130706432 <= ip < 2147483648, ProxyAddress::V6(ip) => ip == 1, ProxyAddress::Unparsed => false }) && user@.len() == 0 && password is None && query is None && fragment is None)
}

pub open spec fn archive_route_rule(path: &[u8], prefix: &[u8], result: bool) -> bool {
    result <==> (crate::enforcement::matches_at(path@, prefix@, 0))
}

pub open spec fn central_entries_rule(entries: usize, result: bool) -> bool {
    result <==> (entries < 4097)
}

pub open spec fn archive_entry_rule(symlink: bool, result: bool) -> bool {
    result <==> (!symlink)
}

pub open spec fn entry_name_rule(length: usize, result: bool) -> bool {
    result <==> (length > 0)
}

pub open spec fn expanded_length_rule(prior: u64, size: u64, result: Option<u64>) -> bool {
    (result is Some <==> prior as int + size <= 268435456) && (result is Some ==> result->Some_0 == prior as int + size)
}

pub open spec fn checksum_text_rule(text: &[u8], result: bool) -> bool {
    result <==> (text@.len() == 64 && forall|i: int| 0 <= i < 64 ==> crate::proxy_path::hexadecimal_digit(#[trigger] text@[i]) is Some)
}
}

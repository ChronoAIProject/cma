use cma_runtime::skill_archive::*;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_cache_parent(metadata: Option<(bool, bool)>) {
    let result = cache_parent(metadata);
    let ok = cache_parent(Some((true, false)));
    let no = cache_parent(None);
    assert(ok && !no && (result <==> (metadata is Some && metadata->Some_0.0 && !metadata->Some_0.1))); // checks cache_parent_rule with skill_archive_client::check_cache_parent in skill_archive::skill_archive_boundaries
}

pub fn check_cache_target(regular: bool, symlink: bool) {
    let result = cache_target(regular, symlink);
    let ok = cache_target(true, false);
    let no = cache_target(true, true);
    assert(ok && !no && (result <==> (!(symlink || !regular)))); // checks cache_target_rule with skill_archive_client::check_cache_target in skill_archive::skill_archive_boundaries
}

pub fn check_cache_unchanged(observed: Option<&[u8]>, expected: &[u8]) {
    let result = cache_unchanged(observed, expected);
    let ok = cache_unchanged(Some(b"a"), b"a");
    let no = cache_unchanged(Some(b"a"), b"ab");
    assert(ok && !no && (result <==> (observed is Some && cma_runtime::enforcement::same_bytes(observed->Some_0@, expected@)))); // checks cache_unchanged_rule with skill_archive_client::check_cache_unchanged in skill_archive::skill_archive_boundaries
}

pub fn check_cache_readable(regular: bool, symlink: bool, length: u64) {
    let result = cache_readable(regular, symlink, length);
    let ok = cache_readable(true, false, 67108864);
    let no = cache_readable(true, false, 67108865);
    assert(ok && !no && (result <==> (regular && !symlink && length <= 64 * 1024 * 1024))); // checks cache_readable_rule with skill_archive_client::check_cache_readable in skill_archive::skill_archive_boundaries
}

pub fn check_archive_status(status: u16) {
    let result = archive_status(status);
    let ok = archive_status(299);
    let no = archive_status(300);
    assert(ok && !no && (result <==> (200 <= status <= 299))); // checks archive_status_rule with skill_archive_client::check_archive_status in skill_archive::skill_archive_boundaries
}

pub fn check_archive_advertised(length: Option<u64>) {
    let result = archive_advertised(length);
    let ok = archive_advertised(None);
    let no = archive_advertised(Some(67108865));
    assert(ok && !no && (result <==> (length is Some ==> length->Some_0 <= 64 * 1024 * 1024))); // checks archive_advertised_rule with skill_archive_client::check_archive_advertised in skill_archive::skill_archive_boundaries
}

pub fn check_archive_append(stored: usize, chunk: usize) {
    let result = archive_append(stored, chunk);
    let ok = archive_append(67108863, 1);
    let no = archive_append(67108864, 1);
    assert(ok && !no && (result <==> (stored as int + chunk <= 64 * 1024 * 1024))); // checks archive_append_rule with skill_archive_client::check_archive_append in skill_archive::skill_archive_boundaries
}

pub fn check_proxy_host(address: ProxyAddress) {
    let result = proxy_host(address);
    let ok = proxy_host(ProxyAddress::V4(0x7fffffff));
    let no = proxy_host(ProxyAddress::V4(0x80000000));
    assert(ok && !no && (result <==> (match address { ProxyAddress::V4(ip) => 2130706432 <= ip < 2147483648, ProxyAddress::V6(ip) => ip == 1, ProxyAddress::Unparsed => false }))); // checks proxy_host_rule with skill_archive_client::check_proxy_host in skill_archive::skill_archive_boundaries
}

pub fn check_proxy_origin(scheme: &str, address: ProxyAddress, user: &str, password: Option<&str>, query: Option<&str>, fragment: Option<&str>) {
    proof { reveal_strlit("http"); reveal_strlit(""); }
    let result = proxy_origin(scheme, address, user, password, query, fragment);
    let ok = proxy_origin("http", ProxyAddress::V6(1), "", None, None, None);
    let no = proxy_origin("http", ProxyAddress::V6(1), "", Some(""), None, None);
    assert(ok && !no && (result <==> (scheme@ == "http"@ && (match address { ProxyAddress::V4(ip) => 2130706432 <= ip < 2147483648, ProxyAddress::V6(ip) => ip == 1, ProxyAddress::Unparsed => false }) && user@.len() == 0 && password is None && query is None && fragment is None))); // checks proxy_origin_rule with skill_archive_client::check_proxy_origin in skill_archive::skill_archive_boundaries
}

pub fn check_archive_route(path: &[u8], prefix: &[u8]) {
    let result = archive_route(path, prefix);
    let ok = archive_route(b"/a/", b"/a/");
    let no = archive_route(b"/a", b"/a/");
    assert(ok && !no && (result <==> (cma_runtime::enforcement::matches_at(path@, prefix@, 0)))); // checks archive_route_rule with skill_archive_client::check_archive_route in skill_archive::skill_archive_boundaries
}

pub fn check_central_entries(entries: usize) {
    let result = central_entries(entries);
    let ok = central_entries(4096);
    let no = central_entries(4097);
    assert(ok && !no && (result <==> (entries < 4097))); // checks central_entries_rule with skill_archive_client::check_central_entries in skill_archive::skill_archive_boundaries
}

pub fn check_archive_entry(symlink: bool) {
    let result = archive_entry(symlink);
    let ok = archive_entry(false);
    let no = archive_entry(true);
    assert(ok && !no && (result <==> (!symlink))); // checks archive_entry_rule with skill_archive_client::check_archive_entry in skill_archive::skill_archive_boundaries
}

pub fn check_entry_name(length: usize) {
    let result = entry_name(length);
    let ok = entry_name(1);
    let no = entry_name(0);
    assert(ok && !no && (result <==> (length > 0))); // checks entry_name_rule with skill_archive_client::check_entry_name in skill_archive::skill_archive_boundaries
}

pub fn check_expanded_length(prior: u64, size: u64) {
    let result = expanded_length(prior, size);
    let ok = expanded_length(268435455, 1);
    let no = expanded_length(268435456, 1);
    assert(ok == Some(268435456u64) && no == None && (result is Some ==> result->Some_0 == prior as int + size)); // checks expanded_length_rule with skill_archive_client::check_expanded_length in skill_archive::skill_archive_boundaries
}

pub fn check_checksum_text(text: &[u8]) {
    let result = checksum_text(text);
    let ok = checksum_text(&[65u8;64]);
    let no = checksum_text(&[65u8;63]);
    assert(ok && !no && (result <==> (text@.len() == 64 && forall|i: int| 0 <= i < 64 ==> cma_runtime::proxy_path::hexadecimal_digit(#[trigger] text@[i]) is Some))); // checks checksum_text_rule with skill_archive_client::check_checksum_text in skill_archive::skill_archive_boundaries
}
}

use cma_runtime::skill_limits::*;
use vstd::prelude::*;

verus! {

pub fn check_retention_charge(incoming: u64) {
    let result = retention_charge(incoming);
    let ok = retention_charge(1);
    let no = retention_charge(u64::MAX);
    assert(ok == 4097u64 && no == u64::MAX && (result >= incoming)); // checks retention_charge_rule with skill_limits_client::check_retention_charge in skill_limits::skill_limits_boundaries
}

pub fn check_retention_slot(others: usize) {
    let result = retention_slot(others);
    let ok = retention_slot(30);
    let no = retention_slot(31);
    assert(ok == Some(31usize) && no is None && (result is Some ==> result->Some_0 <= 31 && result->Some_0 > others)); // checks retention_slot_rule with skill_limits_client::check_retention_slot in skill_limits::skill_limits_boundaries
}

pub fn check_retention_capacity(total: u64) {
    let result = retention_capacity(total);
    let ok = retention_capacity(536870912);
    let no = retention_capacity(536870913);
    assert(ok && !no && (result ==> total <= 536870912)); // checks retention_capacity_rule with skill_limits_client::check_retention_capacity in skill_limits::skill_limits_boundaries
}

pub fn check_retention_node(seen: usize, depth: usize) {
    let result = retention_node(seen, depth);
    let ok = retention_node(16383, 128);
    let no = retention_node(16384, 0);
    assert(ok == Some(16384usize) && no == None && (result is Some ==> depth <= 128 && result->Some_0 <= 16384)); // checks retention_node_rule with skill_limits_client::check_retention_node in skill_limits::skill_limits_boundaries
}

pub fn check_retention_entry(directory: bool, regular: bool, symlink: bool) {
    let result = retention_entry(directory, regular, symlink);
    let ok = retention_entry(false, true, false);
    let no = retention_entry(false, true, true);
    assert(ok == Some(false) && no == None && (result == Some(false) ==> regular && !symlink)); // checks retention_entry_rule with skill_limits_client::check_retention_entry in skill_limits::skill_limits_boundaries
}

pub fn check_retention_sum(prior: u64, length: u64) {
    let result = retention_sum(prior, length);
    let ok = retention_sum(536870911, 1);
    let no = retention_sum(u64::MAX, 1);
    assert(ok == Some(536870912u64) && no == None && (result is Some ==> result->Some_0 <= 536870912 && result->Some_0 >= prior)); // checks retention_sum_rule with skill_limits_client::check_retention_sum in skill_limits::skill_limits_boundaries
}

pub fn check_archive_source(regular: bool, links: u64) {
    let result = archive_source(regular, links);
    let ok = archive_source(true, 1);
    let no = archive_source(true, 2);
    assert(ok && !no && (result ==> regular && links == 1)); // checks archive_source_rule with skill_limits_client::check_archive_source in skill_limits::skill_limits_boundaries
}

pub fn check_archive_mode(mode: u32) {
    assert(0o4755u32 & 511u32 == 0o755u32 && 0o7000u32 & 511u32 == 0) by(bit_vector);
    let result = archive_mode(mode);
    let ok = archive_mode(0o4755);
    let no = archive_mode(0o7000);
    assert(ok == 0o755u32 && no == 0u32 && (result == mode & 511u32)); // checks archive_mode_rule with skill_limits_client::check_archive_mode in skill_limits::skill_limits_boundaries
}

pub fn check_snapshot_entry(seen: usize) {
    let result = snapshot_entry(seen);
    let ok = snapshot_entry(8191);
    let no = snapshot_entry(8192);
    assert(ok == Some(8192usize) && no == None && (result is Some ==> result->Some_0 <= 8192)); // checks snapshot_entry_rule with skill_limits_client::check_snapshot_entry in skill_limits::skill_limits_boundaries
}

pub fn check_snapshot_kind(mode: u32, mask: u32, directory: u32, regular: u32) {
    assert(0o40755u32 & 0o170000u32 == 0o40000u32 && 0o120777u32 & 0o170000u32 == 0o120000u32) by(bit_vector);
    let result = snapshot_kind(mode, mask, directory, regular);
    let ok = snapshot_kind(0o40755, 0o170000, 0o40000, 0o100000);
    let no = snapshot_kind(0o120777, 0o170000, 0o40000, 0o100000);
    assert(ok == Some(true) && no == None && (result == Some(true) ==> mode & mask == directory)); // checks snapshot_kind_rule with skill_limits_client::check_snapshot_kind in skill_limits::skill_limits_boundaries
}

pub fn check_snapshot_bytes(consumed: u64, file: u64) {
    let result = snapshot_bytes(consumed, file);
    let ok = snapshot_bytes(268435455, 1);
    let no = snapshot_bytes(1, u64::MAX);
    assert(ok == Some(268435456u64) && no == None && (result is Some ==> result->Some_0 <= 268435456)); // checks snapshot_bytes_rule with skill_limits_client::check_snapshot_bytes in skill_limits::skill_limits_boundaries
}

pub fn check_digest_chunk(remaining: u64) {
    let result = digest_chunk(remaining);
    let ok = digest_chunk(65537);
    let no = digest_chunk(1);
    assert(ok == 65536usize && no == 1usize && (result <= remaining && result <= 65536)); // checks digest_chunk_rule with skill_limits_client::check_digest_chunk in skill_limits::skill_limits_boundaries
}

pub fn check_digest_progress(remaining: u64, count: usize) {
    let result = digest_progress(remaining, count);
    let ok = digest_progress(8, 8);
    let no = digest_progress(9, 0);
    assert(ok == Some(0u64) && no == None && (result is Some ==> result->Some_0 < remaining)); // checks digest_progress_rule with skill_limits_client::check_digest_progress in skill_limits::skill_limits_boundaries
}

pub fn check_copy_fallback(code: Option<i32>, cross_volume: i32) {
    let result = copy_fallback(code, cross_volume);
    let ok = copy_fallback(Some(18), 18);
    let no = copy_fallback(None, 18);
    assert(ok && !no && (result ==> code is Some)); // checks copy_fallback_rule with skill_limits_client::check_copy_fallback in skill_limits::skill_limits_boundaries
}

pub fn check_linked_content(links: u64) {
    let result = linked_content(links);
    let ok = linked_content(1);
    let no = linked_content(2);
    assert(ok && !no && (result ==> links == 1)); // checks linked_content_rule with skill_limits_client::check_linked_content in skill_limits::skill_limits_boundaries
}
}

use cma_runtime::retirement_evidence::*;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_bounded_receipt(length: usize) {
    let result = bounded_receipt(length);
    let ok = bounded_receipt(4096);
    let no = bounded_receipt(4097);
    assert(ok && !no && (result <==> (length < 4097))); // checks bounded_receipt_rule with retirement_evidence_client::check_bounded_receipt in retirement_evidence::retirement_evidence_boundaries
}

pub fn check_purge_owner(action: &str, recorded: &str, requested: &str) {
    proof { reveal_strlit("purge_agent_slot"); reveal_strlit("s"); reveal_strlit("t"); }
    let result = purge_owner(action, recorded, requested);
    let ok = purge_owner("purge_agent_slot","s","s");
    let no = purge_owner("purge_agent_slot","s","t");
    assert(ok && !no && (result <==> (action@ == "purge_agent_slot"@ && recorded@ == requested@))); // checks purge_owner_rule with retirement_evidence_client::check_purge_owner in retirement_evidence::retirement_evidence_boundaries
}

pub fn check_purge_subject(recorded: &str, current: &str) {
    proof { reveal_strlit("s"); reveal_strlit("s2"); }
    let result = purge_subject(recorded, current);
    let ok = purge_subject("s","s");
    let no = purge_subject("s","s2");
    assert(ok && !no && (result <==> (recorded@ == current@))); // checks purge_subject_rule with retirement_evidence_client::check_purge_subject in retirement_evidence::retirement_evidence_boundaries
}

pub fn check_purge_stamps(recorded: u64, request: u64, observed: u64) {
    let result = purge_stamps(recorded, request, observed);
    let ok = purge_stamps(4,4,4);
    let no = purge_stamps(4,4,3);
    assert(ok && !no && (result <==> (0 < recorded <= observed && request == recorded))); // checks purge_stamps_rule with retirement_evidence_client::check_purge_stamps in retirement_evidence::retirement_evidence_boundaries
}

pub fn check_purge_terminal(generation: u64, rank: u64, revision: u64) {
    let result = purge_terminal(generation, rank, revision);
    let ok = purge_terminal(1,1,1);
    let no = purge_terminal(1,0,1);
    assert(ok && !no && (result <==> (generation > 0 && rank > 0 && revision > 0))); // checks purge_terminal_rule with retirement_evidence_client::check_purge_terminal in retirement_evidence::retirement_evidence_boundaries
}

pub fn check_purge_boot(saved: Option<&str>, bound: Option<&str>) {
    let result = purge_boot(saved, bound);
    let ok = purge_boot(None, None);
    let no = purge_boot(None, Some(""));
    assert(ok && !no && (result <==> ((saved is None && bound is None) || (saved is Some && bound is Some && saved->Some_0@ == bound->Some_0@)))); // checks purge_boot_rule with retirement_evidence_client::check_purge_boot in retirement_evidence::retirement_evidence_boundaries
}

pub fn check_bounded_sources(rows: usize, total: Option<usize>) {
    let result = bounded_sources(rows, total);
    let ok = bounded_sources(64, Some(2097152));
    let no = bounded_sources(0, Some(0));
    assert(ok && !no && (result <==> (1 <= rows <= 64 && total is Some && total->Some_0 <= 2 * 1024 * 1024))); // checks bounded_sources_rule with retirement_evidence_client::check_bounded_sources in retirement_evidence::retirement_evidence_boundaries
}

pub fn check_source_order(before: (u8, &[u8], &[u8]), after: (u8, &[u8], &[u8])) {
    let result = source_order(before, after);
    let ok = source_order((3, b"a", b"x"), (4, b"a", b"x"));
    let no = source_order((4, b"a", b"x"), (3, b"a", b"x"));
    assert(ok && !no && (result <==> (before.0 < after.0 || (before.0 == after.0 && (cma_runtime::retained_exclusions::archive_byte_less(before.1@, after.1@) || (cma_runtime::enforcement::same_bytes(before.1@, after.1@) && cma_runtime::retained_exclusions::archive_byte_less(before.2@, after.2@))))))); // checks source_order_rule with retirement_evidence_client::check_source_order in retirement_evidence::retirement_evidence_boundaries
}

pub fn check_raw_source_width(bytes: usize) {
    let result = raw_source_width(bytes);
    let ok = raw_source_width(2097152);
    let no = raw_source_width(2097153);
    assert(ok && !no && (result <==> (bytes < 2097153))); // checks raw_source_width_rule with retirement_evidence_client::check_raw_source_width in retirement_evidence::retirement_evidence_boundaries
}

pub fn check_legacy_row_width(bytes: usize) {
    let result = legacy_row_width(bytes);
    let ok = legacy_row_width(8388608);
    let no = legacy_row_width(8388609);
    assert(ok && !no && (result <==> (bytes < 8388609))); // checks legacy_row_width_rule with retirement_evidence_client::check_legacy_row_width in retirement_evidence::retirement_evidence_boundaries
}

pub fn check_archive_row_room(payload: usize, scope: usize, key: usize, ceiling: usize) {
    let result = archive_row_room(payload, scope, key, ceiling);
    let ok = archive_row_room(4, 8, 2, 270);
    let no = archive_row_room(4, 8, 2, 269);
    assert(ok && !no && (result <==> (payload as int + scope + key + 256 <= ceiling))); // checks archive_row_room_rule with retirement_evidence_client::check_archive_row_room in retirement_evidence::retirement_evidence_boundaries
}

pub fn check_compact_field_width(length: usize) {
    let result = compact_field_width(length);
    let ok = compact_field_width(1398104);
    let no = compact_field_width(1398105);
    assert(ok && !no && (result <==> (length <= 349526 * 4))); // checks compact_field_width_rule with retirement_evidence_client::check_compact_field_width in retirement_evidence::retirement_evidence_boundaries
}

pub fn check_decoded_field_width(length: usize) {
    let result = decoded_field_width(length);
    let ok = decoded_field_width(1048576);
    let no = decoded_field_width(1048577);
    assert(ok && !no && (result <==> (length <= 1024 * 1024))); // checks decoded_field_width_rule with retirement_evidence_client::check_decoded_field_width in retirement_evidence::retirement_evidence_boundaries
}

pub fn check_disappearance_pair(generation: u64, authority: Option<u64>, operation: Option<u64>) {
    let result = disappearance_pair(generation, authority, operation);
    let ok = disappearance_pair(4, Some(4), Some(4));
    let no = disappearance_pair(4, Some(4), Some(5));
    assert(ok && !no && (result <==> (authority is Some && operation is Some && authority->Some_0 == generation && operation->Some_0 == generation))); // checks disappearance_pair_rule with retirement_evidence_client::check_disappearance_pair in retirement_evidence::retirement_evidence_boundaries
}
}

use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn bounded_receipt_rule(length: usize, result: bool) -> bool {
    result <==> (length < 4097)
}

pub open spec fn purge_owner_rule(action: &str, recorded: &str, requested: &str, result: bool) -> bool {
    result <==> (action@ == "purge_agent_slot"@ && recorded@ == requested@)
}

pub open spec fn purge_subject_rule(recorded: &str, current: &str, result: bool) -> bool {
    result <==> (recorded@ == current@)
}

pub open spec fn purge_stamps_rule(recorded: u64, request: u64, observed: u64, result: bool) -> bool {
    result <==> (0 < recorded <= observed && request == recorded)
}

pub open spec fn purge_terminal_rule(generation: u64, rank: u64, revision: u64, result: bool) -> bool {
    result <==> (generation > 0 && rank > 0 && revision > 0)
}

pub open spec fn purge_boot_rule(saved: Option<&str>, bound: Option<&str>, result: bool) -> bool {
    result <==> ((saved is None && bound is None) || (saved is Some && bound is Some && saved->Some_0@ == bound->Some_0@))
}

pub open spec fn bounded_sources_rule(rows: usize, total: Option<usize>, result: bool) -> bool {
    result <==> (1 <= rows <= 64 && total is Some && total->Some_0 <= 2 * 1024 * 1024)
}

pub open spec fn source_order_rule(before: (u8, &[u8], &[u8]), after: (u8, &[u8], &[u8]), result: bool) -> bool {
    result <==> (before.0 < after.0 || (before.0 == after.0 && (crate::retained_exclusions::archive_byte_less(before.1@, after.1@) || (crate::enforcement::same_bytes(before.1@, after.1@) && crate::retained_exclusions::archive_byte_less(before.2@, after.2@)))))
}

pub open spec fn raw_source_width_rule(bytes: usize, result: bool) -> bool {
    result <==> (bytes < 2097153)
}

pub open spec fn legacy_row_width_rule(bytes: usize, result: bool) -> bool {
    result <==> (bytes < 8388609)
}

pub open spec fn archive_row_room_rule(payload: usize, scope: usize, key: usize, ceiling: usize, result: bool) -> bool {
    result <==> (payload as int + scope + key + 256 <= ceiling)
}

pub open spec fn compact_field_width_rule(length: usize, result: bool) -> bool {
    result <==> (length <= 349526 * 4)
}

pub open spec fn decoded_field_width_rule(length: usize, result: bool) -> bool {
    result <==> (length <= 1024 * 1024)
}

pub open spec fn disappearance_pair_rule(generation: u64, authority: Option<u64>, operation: Option<u64>, result: bool) -> bool {
    result <==> (authority is Some && operation is Some && authority->Some_0 == generation && operation->Some_0 == generation)
}
}

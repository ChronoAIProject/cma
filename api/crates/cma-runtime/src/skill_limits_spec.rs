
verus! {

pub open spec fn retention_charge_rule(incoming: u64, result: u64) -> bool {
    result as int == if incoming as int + 4096 <= u64::MAX { incoming as int + 4096 } else { u64::MAX as int }
}

pub open spec fn retention_slot_rule(others: usize, result: Option<usize>) -> bool {
    (result is Some <==> others as int + 2 <= 32) && (result is Some ==> result->Some_0 == others as int + 1)
}

pub open spec fn retention_capacity_rule(total: u64, result: bool) -> bool {
    result <==> total <= 536870912
}

pub open spec fn retention_node_rule(seen: usize, depth: usize, result: Option<usize>) -> bool {
    (result is Some <==> seen as int + 1 <= 16384 && depth <= 128) && (result is Some ==> result->Some_0 == seen as int + 1)
}

pub open spec fn retention_entry_rule(directory: bool, regular: bool, symlink: bool, result: Option<bool>) -> bool {
    (result == Some(true) <==> directory) && (result == Some(false) <==> !directory && regular && !symlink) && (result is None <==> !directory && (!regular || symlink))
}

pub open spec fn retention_sum_rule(prior: u64, length: u64, result: Option<u64>) -> bool {
    (result is Some <==> prior as int + length <= 536870912) && (result is Some ==> result->Some_0 == prior as int + length)
}

pub open spec fn archive_source_rule(regular: bool, links: u64, result: bool) -> bool {
    result <==> !(links != 1 || !regular)
}

pub open spec fn archive_mode_rule(mode: u32, result: u32) -> bool {
    result == mode & 511u32
}

pub open spec fn snapshot_entry_rule(seen: usize, result: Option<usize>) -> bool {
    (result is Some <==> seen as int + 1 <= 8192) && (result is Some ==> result->Some_0 == seen as int + 1)
}

pub open spec fn snapshot_kind_rule(mode: u32, mask: u32, directory: u32, regular: u32, result: Option<bool>) -> bool {
    (result == Some(true) <==> mode & mask == directory) && (result == Some(false) <==> mode & mask != directory && mode & mask == regular) && (result is None <==> mode & mask != directory && mode & mask != regular)
}

pub open spec fn snapshot_bytes_rule(consumed: u64, file: u64, result: Option<u64>) -> bool {
    (result is Some <==> consumed as int + file <= 268435456) && (result is Some ==> result->Some_0 == consumed as int + file)
}

pub open spec fn digest_chunk_rule(remaining: u64, result: usize) -> bool {
    result <= 65536 && result <= remaining && (result == 65536 || result == remaining)
}

pub open spec fn digest_progress_rule(remaining: u64, count: usize, result: Option<u64>) -> bool {
    (result is Some <==> 0 < count <= remaining) && (result is Some ==> result->Some_0 as int + count == remaining)
}

pub open spec fn copy_fallback_rule(code: Option<i32>, cross_volume: i32, result: bool) -> bool {
    result <==> code == Some(cross_volume)
}

pub open spec fn linked_content_rule(links: u64, result: bool) -> bool {
    result <==> 0 < links <= 1
}
}

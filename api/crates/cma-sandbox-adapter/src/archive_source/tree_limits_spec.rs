verus! {

pub open spec fn archive_depth_rule(depth: usize, allowed: bool) -> bool {
    allowed == (depth < 65)
}

pub open spec fn archive_entry_slot_rule(count: usize, available: bool) -> bool {
    available == (count as int + 1 <= 200_000)
}

}

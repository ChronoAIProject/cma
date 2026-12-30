use cma_kit_mongo::point_read::next_byte_total;

verus! {

pub fn check_point_read_byte_budget(used: usize, added: usize, limit: usize) {
    let actual = next_byte_total(used, added, limit);
    match actual {
        Some(n) => assert(n as int == used as int + added as int && n <= limit),
        None => assert(used as int + added as int > limit as int),
    }
    let full = next_byte_total(7, 25, 32);
    let empty = next_byte_total(32, 0, 32);
    let excess = next_byte_total(8, 25, 32);
    let over_limit = next_byte_total(33, 0, 32);
    let overflow = next_byte_total(usize::MAX, 1, usize::MAX);
    assert(full == Some(32usize) && empty == Some(32usize) && excess.is_none()
        && over_limit.is_none() && overflow.is_none()); // checks byte_total_rule as point-read-budget with check_point_read_byte_budget in point_read::id_read_preserves_session_bytes_and_bound
}

} // verus!

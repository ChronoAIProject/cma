verus! {

#[verifier::prophetic]
pub open spec fn parent_shard_matches<P: FnOnce() -> u16>(parent_shard: P, shard: u16) -> bool {
    parent_shard.ensures((), shard)
}

#[verifier::prophetic]
pub open spec fn candidate_placement_result<P: FnOnce() -> u16, A: FnOnce(u16) -> bool>(
    scope_revision: u64,
    candidate_revision: u64,
    shard: u16,
    parent_shard: P,
    assigned: A,
    accepted: bool,
) -> bool {
    if scope_revision != candidate_revision {
        !accepted
    } else {
        let wrong_shard = exists|actual: u16| #[trigger] parent_shard.ensures((), actual)
            && actual != shard;
        wrong_shard && !accepted
            || parent_shard_matches(parent_shard, shard) && assigned.ensures((shard,), accepted)
    }
}

}

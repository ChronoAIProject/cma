use layer2_core::sandbox::store::lifecycle_write::{
    lifecycle_agent_revision, LifecycleWriteRefusal,
};

verus! {

pub fn check_lifecycle_agent_revision(stored: Option<u64>, expected: u64, proposed: u64) {
    let observed = lifecycle_agent_revision(stored, expected, proposed);
    let applied = lifecycle_agent_revision(Some(7), 7, 8);
    let stale = lifecycle_agent_revision(Some(8), 7, 8);
    let skipped = lifecycle_agent_revision(Some(7), 7, 9);
    let last = lifecycle_agent_revision(Some(u64::MAX - 1), u64::MAX - 1, u64::MAX);
    let overflow = lifecycle_agent_revision(Some(u64::MAX), u64::MAX, 0);
    let absent = lifecycle_agent_revision(None, u64::MAX, 0);
    let ghost exact = stored == Some(expected) && proposed as int == expected as int + 1;
    let ghost applicable = (observed is Ok) == exact;
    let ghost missing = (observed == Err(LifecycleWriteRefusal::Missing)) == (stored is None);
    assert(applicable && missing && applied is Ok && stale == Err(LifecycleWriteRefusal::Conflict) && skipped == Err(LifecycleWriteRefusal::Conflict) && last is Ok && overflow == Err(LifecycleWriteRefusal::Conflict) && absent == Err(LifecycleWriteRefusal::Missing)); // checks lifecycle_agent_revision_rule with check_lifecycle_agent_revision in lifecycle_agent_write_requires_the_exact_next_revision
}

} // verus!

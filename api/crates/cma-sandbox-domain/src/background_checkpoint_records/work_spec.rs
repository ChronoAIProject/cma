verus! {

pub open spec fn background_checkpoint_lease_value(lease: &Option<BackgroundCheckpointLease>)
    -> Option<(Seq<char>, u64, Seq<char>)>
{
    match lease {
        Some(lease) => Some((lease.holder@, lease.fence, lease.expires_at@)),
        None => None,
    }
}

pub closed spec fn background_checkpoint_work_value(work: &BackgroundCheckpointWork)
    -> (Seq<char>, u64, u32, Option<(Seq<char>, u64, Seq<char>)>)
{
    (work.ready_at@, work.next_fence, work.attempts, background_checkpoint_lease_value(&work.lease))
}

pub open spec fn background_checkpoint_work_equality_rule(
    left: &BackgroundCheckpointWork,
    right: &BackgroundCheckpointWork,
    equal: bool,
) -> bool {
    equal == (background_checkpoint_work_value(left) == background_checkpoint_work_value(right))
}

} // verus!

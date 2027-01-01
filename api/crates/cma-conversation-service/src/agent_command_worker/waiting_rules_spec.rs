verus! {
    pub open spec fn queue_ended_rule(deadline: Option<u64>, now: Option<u64>, ended: bool) -> bool {
        ended <==> deadline is Some && now is Some && deadline->Some_0 <= now->Some_0
    }

    pub open spec fn claimable_rule(work: Waiting, now: Option<u64>, free: bool) -> bool {
        free <==> {
            &&& work.state is Queued
            &&& !work.dispatched
            &&& !(work.lease matches WorkLease::Until(Some(until)) && now is Some && now->Some_0 < until)
        }
    }
}

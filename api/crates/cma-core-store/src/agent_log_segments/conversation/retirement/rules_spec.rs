verus! {

pub open spec fn retired_status_rule(status: &str, retired: bool) -> bool {
    retired <==> status@ == "retired"@ || status@ == "deleted"@ || status@ == "removed"@
}

pub open spec fn retirement_closes_rule(facts: RetirementFacts<'_>, closes: bool) -> bool {
    closes <==> {
        &&& facts.entry matches Some(entry) && entry.agent@ == facts.agent@ && entry.sequence == facts.head && entry.event is Deleted
        &&& facts.status is Deleted && !facts.active_turn
        &&& facts.operation matches Some(operation) && operation@.len() > 0
        &&& (facts.stored_status matches Some(status) ==> retired_status_rule(status, false))
    }
}

pub open spec fn retirement_fence_rule(stored: StoredLease, fence: Result<RetirementFence, FenceRefusal>) -> bool {
    match stored {
        StoredLease::Absent => fence == Ok::<_, FenceRefusal>(RetirementFence { current: None, next: 1 }),
        StoredLease::Fence(value) => if value < 0 {
            fence == Err::<RetirementFence, _>(FenceRefusal::InvalidFence)
        } else if value == i64::MAX {
            fence == Err::<RetirementFence, _>(FenceRefusal::Exhausted)
        } else {
            fence matches Ok(taken) && taken.current == Some(value) && taken.next as int == value + 1
        },
        StoredLease::Unfenced => fence == Err::<RetirementFence, _>(FenceRefusal::InvalidFence),
        StoredLease::Other => fence == Err::<RetirementFence, _>(FenceRefusal::InvalidLease),
    }
}

pub open spec fn retirement_condition_rule(current: Option<i64>, condition: RetirementCondition) -> bool {
    &&& condition.fence.0@ == "op_lease.op_fence"@
    &&& condition.fence.1 == current
    &&& condition.closed.0@ == "status"@
    &&& condition.closed.1[0]@ == "retired"@
    &&& condition.closed.1[1]@ == "deleted"@
    &&& condition.closed.1[2]@ == "removed"@
}

pub open spec fn retirement_settlement_rule(asked: bool, revision: u64, settlement: RetirementSettlement) -> bool {
    &&& (settlement is Unasked <==> !asked)
    &&& (settlement matches RetirementSettlement::Observed(stored) ==> stored as int == revision)
    &&& (settlement is Overflow <==> asked && revision > i64::MAX)
}

pub open spec fn retirement_stored_lease_rule(cell: LeaseCell, stored: StoredLease) -> bool {
    match cell {
        LeaseCell::Missing => stored is Absent,
        LeaseCell::Null => stored is Absent,
        LeaseCell::Record(FenceCell::Int32(fence)) => (stored matches StoredLease::Fence(value) && value as int == fence as int),
        LeaseCell::Record(FenceCell::Int64(fence)) => stored == StoredLease::Fence(fence),
        LeaseCell::Record(_) => stored is Unfenced,
        LeaseCell::Other => stored is Other,
    }
}

}

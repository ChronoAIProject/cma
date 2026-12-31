verus! {

pub open spec fn guarded_mutation_status_rule(status: u16, result: GuardedStatus) -> bool {
    match result {
        GuardedStatus::CheckStaleFence => status == 409,
        GuardedStatus::Unavailable => status == 429 || 500 <= status < 600,
        GuardedStatus::CheckReceipt => 200 <= status < 300,
        GuardedStatus::Reject => status != 409 && status != 429
            && !(500 <= status < 600) && !(200 <= status < 300),
    }
}

pub open spec fn guarded_mutation_fence_rule(request: u64, observed: GuardedFence, allowed: bool) -> bool {
    match observed {
        GuardedFence::Stale(current) => allowed == (current > request),
        GuardedFence::Acknowledged(applied) => allowed == (applied == request),
    }
}

}

verus! {

pub open spec fn parent_renewal_rule(
    parent_owner: &str, claimed_owner: &str, retirement_pending: bool, capture_pending: bool,
    rotating: bool, lifecycle_deferred: bool, result: bool,
) -> bool {
    result <==> (
        parent_owner@ == claimed_owner@ && !retirement_pending && !capture_pending
            && !rotating && !lifecycle_deferred
    )
}

/// A fence as it is stored. `Other` is every other BSON type, an Int32 and null included.
pub enum StoredFence {
    Missing,
    Long(i64),
    Other,
}

pub open spec fn fence_term_holds(term: FenceTerm, stored: StoredFence) -> bool {
    match term {
        FenceTerm::Missing => stored is Missing,
        FenceTerm::LongBelow(limit) => stored matches StoredFence::Long(value) && value < limit,
    }
}

pub open spec fn fence_accepted(plan: FenceStep, stored: StoredFence) -> bool {
    fence_term_holds(plan.accepted@[0], stored) || fence_term_holds(plan.accepted@[1], stored)
}

/// A missing fence starts and a stored Long moves up by exactly one without overflow. Nothing else passes.
pub open spec fn fence_step_rule(plan: FenceStep) -> bool {
    &&& forall |stored: StoredFence| #[trigger] fence_accepted(plan, stored) <==>
        (stored is Missing || (stored matches StoredFence::Long(value) && value as int + 1 <= i64::MAX))
    &&& plan.step == 1
}

}

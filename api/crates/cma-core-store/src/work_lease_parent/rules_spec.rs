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

/// A fence as it is stored. A query on an array asks each condition of all elements, not of one.
pub enum StoredFence {
    Missing,
    Long(i64),
    /// `long`: an element is a Long. `least`: the smallest number in it, rounded down.
    Array { long: bool, least: Option<int> },
    /// Every other value, an Int32 and null included.
    Other,
}

/// What the whole update does.
pub enum FenceWrite {
    NoMatch,
    Stored(int),
    /// The row matches, but `$inc` ends with an error and changes nothing.
    Failed,
}

pub open spec fn fence_term_holds(term: FenceTerm, stored: StoredFence) -> bool {
    match term {
        FenceTerm::Missing => stored is Missing,
        FenceTerm::LongBelow(limit) => match stored {
            StoredFence::Long(value) => value < limit,
            StoredFence::Array { long, least } => long && (least matches Some(least) && least < limit),
            _ => false,
        },
    }
}

pub open spec fn fence_accepted(plan: FenceStep, stored: StoredFence) -> bool {
    fence_term_holds(plan.accepted@[0], stored) || fence_term_holds(plan.accepted@[1], stored)
}

pub open spec fn fence_write(plan: FenceStep, stored: StoredFence) -> FenceWrite {
    if !fence_accepted(plan, stored) {
        FenceWrite::NoMatch
    } else {
        match stored {
            StoredFence::Missing => FenceWrite::Stored(plan.step as int),
            StoredFence::Long(value) => if value + plan.step <= i64::MAX {
                FenceWrite::Stored(value + plan.step)
            } else {
                FenceWrite::Failed
            },
            _ => FenceWrite::Failed,
        }
    }
}

/// A missing fence starts at one and a stored Long moves up by one without overflow. Nothing else is ever written.
pub open spec fn fence_step_rule(plan: FenceStep) -> bool {
    forall |stored: StoredFence| #[trigger] fence_write(plan, stored) == match stored {
        StoredFence::Missing => FenceWrite::Stored(1),
        StoredFence::Long(value) => if value < i64::MAX { FenceWrite::Stored(value + 1) } else { FenceWrite::NoMatch },
        StoredFence::Array { long, least } =>
            if long && (least matches Some(least) && least < i64::MAX) { FenceWrite::Failed } else { FenceWrite::NoMatch },
        StoredFence::Other => FenceWrite::NoMatch,
    }
}

}

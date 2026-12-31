verus! {

pub open spec fn startup_pin_parts_rule<P, R>(request: Option<&P>, receiver: Option<&R>, pin: OpenPin<'_, P, R>) -> bool {
    match (request, receiver) {
        (Some(request), Some(receiver)) => pin == OpenPin::Stored(request, receiver),
        (request, receiver) => pin == if request is None && receiver is None { OpenPin::None } else { OpenPin::Incomplete },
    }
}

pub open spec fn same_present_text(stored: Option<&str>, claimed: Option<&str>) -> bool {
    stored is Some && claimed is Some && stored->0@ == claimed->0@
}

pub open spec fn same_open_target(stored: &OpenTarget<'_>, claimed: &OpenTarget<'_>) -> bool {
    &&& same_present_text(stored.key, claimed.key)
    &&& same_present_text(stored.base, claimed.base)
    &&& stored.agent@ == claimed.agent@
    &&& stored.workspace@ == claimed.workspace@
    &&& stored.worktree@ == claimed.worktree@
}

#[verifier::prophetic]
pub open spec fn startup_open_pin_rule<R, F: FnOnce(&R, &R) -> bool>(
    receiver: (&R, &R), stored: &OpenTarget<'_>, claimed: &OpenTarget<'_>, same: F, fits: bool,
) -> bool {
    if fits {
        same_open_target(stored, claimed) && same.ensures(receiver, true)
    } else {
        !same_open_target(stored, claimed) || same.ensures(receiver, false)
    }
}

#[verifier::prophetic]
pub open spec fn startup_reservation_kept_rule<D, F: FnOnce(&D, &D) -> bool>(
    checkout_refused: bool, stored: Option<&D>, sent: &D, same: F, kept: bool,
) -> bool {
    if kept {
        !checkout_refused && stored is Some && same.ensures((stored->0, sent), true)
    } else {
        checkout_refused || stored is None || same.ensures((stored->0, sent), false)
    }
}

pub open spec fn startup_wait_rule(requested: i64, limit: i64, end: i64) -> bool {
    end <= requested && end <= limit && (end == requested || end == limit)
}

pub open spec fn startup_hold_step_rule(stored: Option<StoredHold<'_>>, operation: &str, origin: i64, last: u64, step: HoldStep) -> bool {
    match stored {
        Some(hold) => {
            let own = hold.operation is Some && hold.operation->0@ == operation@ && hold.origin == Some(origin);
            step == if own && 0 < hold.position <= last { HoldStep::Keep(hold.position) } else { HoldStep::OtherOperation }
        },
        None => step == if last < u64::MAX { HoldStep::Append((last + 1) as u64) } else { HoldStep::LogFull },
    }
}

} // verus!

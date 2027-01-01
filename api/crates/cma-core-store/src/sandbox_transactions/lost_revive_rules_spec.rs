verus! {

pub open spec fn lost_revive_recoverable_rule(
    paused: bool, runtime: bool, in_flight: bool, lease: Option<LostReviveLease>, recovers: bool,
) -> bool {
    recovers == (paused && !runtime && !in_flight && lease is Some
        && lease->0.phase is FencingRollback && lease->0.runtime_lost)
}

#[verifier::prophetic]
pub open spec fn revive_rollback_dispatch_rule<L, F: FnOnce(L, L) -> bool>(
    status: SandboxStatus, runtime: bool, in_flight: Option<L>, lease: L, same: F, runtime_lost: bool,
    rolls_back: bool,
) -> bool {
    let due = status is Reviving && !runtime && runtime_lost && in_flight is Some;
    if rolls_back {
        due && same.ensures((in_flight->0, lease), true)
    } else {
        !due || same.ensures((in_flight->0, lease), false)
    }
}

#[verifier::prophetic]
pub open spec fn lost_revive_child_rule<L, F: FnOnce(L, L) -> bool>(
    parked: Option<L>, successor: L, same: F, child: LostReviveChild<L>,
) -> bool {
    match child {
        LostReviveChild::Install => parked is None,
        LostReviveChild::Keep => parked is Some && same.ensures((parked->0, successor), true),
        LostReviveChild::Replace(lease) => parked == Some(lease) && same.ensures((lease, successor), false),
    }
}

pub open spec fn previous_admission_fence_rule(fence: u64, admitted: Option<u64>) -> bool {
    match admitted {
        Some(admitted) => admitted == fence && fence > 0,
        None => fence == 0,
    }
}

pub open spec fn command_receipt_named_rule(
    stored: Option<&str>, digest: &str, named: bool,
) -> bool {
    named == (stored is Some && stored->0@ == digest@)
}

/// The lease in flight has one comparison, and only for a lost runtime of a Revive without a new one.
#[verifier::prophetic]
pub open spec fn revive_dispatch_answers<L, F: FnOnce(L, L) -> bool>(
    status: SandboxStatus, runtime: bool, in_flight: Option<L>, lease: L, same: F, runtime_lost: bool,
) -> bool {
    status is Reviving && !runtime && runtime_lost && in_flight is Some
        ==> crate::rules::answers_one_result_for(same, in_flight->0, lease)
}

/// A parked lease has one comparison with its successor.
#[verifier::prophetic]
pub open spec fn lost_revive_child_answers<L, F: FnOnce(L, L) -> bool>(parked: Option<L>, successor: L, same: F) -> bool {
    parked matches Some(parked) ==> crate::rules::answers_one_result_for(same, parked, successor)
}

} // verus!

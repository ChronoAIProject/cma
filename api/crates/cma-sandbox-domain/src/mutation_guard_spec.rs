use crate::lease::lease_renews_rule;

verus! {

#[verifier::prophetic]
pub open spec fn same_record_has_one_answer<'a, T, Equal: Fn(&'a T, &'a T) -> bool>(
    left: Option<&'a T>, right: Option<&'a T>, equal: Equal,
) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => {
            &&& equal.requires((left, right))
            &&& (equal.ensures((left, right), true) || equal.ensures((left, right), false))
            &&& !(equal.ensures((left, right), true) && equal.ensures((left, right), false))
        },
        _ => true,
    }
}

#[verifier::prophetic]
pub open spec fn same_record_rule<'a, T, Equal: Fn(&'a T, &'a T) -> bool>(
    left: Option<&'a T>, right: Option<&'a T>, equal: Equal, same: bool,
) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => equal.ensures((left, right), same),
        (None, None) => same,
        _ => !same,
    }
}

pub open spec fn lease_unchanged_rule(
    captured: Option<&ActiveOpLease>, current: Option<&ActiveOpLease>, unchanged: bool,
) -> bool {
    unchanged == match (captured, current) {
        (Some(captured), Some(current)) => lease_renews_rule(captured, current, true),
        (None, None) => true,
        _ => false,
    }
}

/// Compare records in serving order. The high-water check comes after both comparisons.
#[verifier::prophetic]
pub open spec fn custody_has_one_answer<'a, Runtime, Checkpoint, SameRuntime, SameCheckpoint>(
    captured: &SandboxCustody<'a, Runtime, Checkpoint>, current: &SandboxCustody<'a, Runtime, Checkpoint>,
    same_runtime: SameRuntime, same_checkpoint: SameCheckpoint,
) -> bool
    where SameRuntime: Fn(&'a Runtime, &'a Runtime) -> bool, SameCheckpoint: Fn(&'a Checkpoint, &'a Checkpoint) -> bool,
{
    (captured.id@ == current.id@ && captured.owner@ == current.owner@
        && captured.revision == current.revision && captured.status == current.status
        && lease_unchanged_rule(captured.lease, current.lease, true)) ==> {
        &&& same_record_has_one_answer(captured.runtime, current.runtime, same_runtime)
        &&& (same_record_rule(captured.runtime, current.runtime, same_runtime, true)
            ==> same_record_has_one_answer(captured.background_checkpoint, current.background_checkpoint, same_checkpoint))
    }
}

#[verifier::prophetic]
pub open spec fn custody_unchanged_rule<'a, Runtime, Checkpoint, SameRuntime, SameCheckpoint>(
    captured: &SandboxCustody<'a, Runtime, Checkpoint>, current: &SandboxCustody<'a, Runtime, Checkpoint>,
    same_runtime: SameRuntime, same_checkpoint: SameCheckpoint, unchanged: bool,
) -> bool
    where SameRuntime: Fn(&'a Runtime, &'a Runtime) -> bool, SameCheckpoint: Fn(&'a Checkpoint, &'a Checkpoint) -> bool,
{
    let identity = captured.id@ == current.id@ && captured.owner@ == current.owner@
        && captured.revision == current.revision && captured.status == current.status
        && captured.checkpoint_high_water == current.checkpoint_high_water
        && lease_unchanged_rule(captured.lease, current.lease, true);
    if unchanged {
        &&& identity
        &&& same_record_rule(captured.runtime, current.runtime, same_runtime, true)
        &&& same_record_rule(captured.background_checkpoint, current.background_checkpoint, same_checkpoint, true)
    } else {
        ||| !identity
        ||| same_record_rule(captured.runtime, current.runtime, same_runtime, false)
        ||| same_record_rule(captured.background_checkpoint, current.background_checkpoint, same_checkpoint, false)
    }
}

}

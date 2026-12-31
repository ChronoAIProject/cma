use crate::lease::lease_renews_rule;
use vstd::std_specs::cmp::PartialEqSpec;

verus! {

pub open spec fn same_record_rule<T: PartialEq>(left: Option<&T>, right: Option<&T>, same: bool) -> bool {
    &&& (left is None || right is None) ==> same == (left is None && right is None)
    &&& (T::obeys_eq_spec() && left is Some && right is Some) ==> same == left->0.eq_spec(right->0)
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

pub open spec fn custody_unchanged_rule<Runtime: PartialEq, Checkpoint: PartialEq>(
    captured: &SandboxCustody<'_, Runtime, Checkpoint>, current: &SandboxCustody<'_, Runtime, Checkpoint>, unchanged: bool,
) -> bool {
    let identity = captured.id@ == current.id@ && captured.owner@ == current.owner@
        && captured.revision == current.revision && captured.status == current.status
        && captured.checkpoint_high_water == current.checkpoint_high_water;
    let whole = identity && lease_unchanged_rule(captured.lease, current.lease, true)
        && same_record_rule(captured.runtime, current.runtime, true)
        && same_record_rule(captured.background_checkpoint, current.background_checkpoint, true);
    &&& unchanged ==> whole
    &&& (Runtime::obeys_eq_spec() && Checkpoint::obeys_eq_spec() && whole) ==> unchanged
}

}

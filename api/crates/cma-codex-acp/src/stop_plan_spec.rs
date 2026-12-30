verus! {

pub open spec fn stop_plan_rule(
    stored_turn: &str,
    stored_key: &str,
    fenced: bool,
    prior_receipt: Option<&str>,
    turn: &str,
    key: &str,
    receipt: &str,
    result: StopPlan,
) -> bool {
    let authorized = !fenced && stored_turn@ == turn@ && stored_key@ == key@;
    let retry = prior_receipt.is_some() && prior_receipt->Some_0@ == receipt@;
    match result {
        StopPlan::Dispatch(to_record) => authorized && prior_receipt.is_none() && receipt@ == to_record@,
        StopPlan::Pending => authorized && retry,
        StopPlan::Hold => !authorized || (prior_receipt.is_some() && !retry),
    }
}

pub open spec fn fence_matches_rule(stored: &FenceTarget, observed: &FenceTarget, fenced: bool, receipt: Option<&str>, result: Option<&str>) -> bool {
    let same = stored.turn@ == observed.turn@ && stored.incarnation@ == observed.incarnation@
        && stored.sequence == observed.sequence;
    result == if !fenced && same { receipt } else { None }
}

}

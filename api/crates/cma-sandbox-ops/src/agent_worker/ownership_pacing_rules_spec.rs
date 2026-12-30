verus! {

pub open spec fn ownership_finish_rule(observed: OwnershipObservation, result: Option<OwnershipFinishPlan>) -> bool {
    match result {
        None => observed == OwnershipObservation::InProgress,
        Some(OwnershipFinishPlan::DetachThenHandoff) => {
            observed != OwnershipObservation::InProgress && observed != OwnershipObservation::Failed
        },
        Some(OwnershipFinishPlan::DetachThenBackgroundHandoff) => observed == OwnershipObservation::Failed,
    }
}

pub open spec fn ownership_defer_rule(live: bool, stopping: bool, deleted: bool, result: bool) -> bool {
    result == ((live, stopping, deleted) == (true, false, false))
}

}

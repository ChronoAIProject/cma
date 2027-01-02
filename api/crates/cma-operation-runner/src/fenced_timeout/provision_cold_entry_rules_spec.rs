verus! {

pub open spec fn cold_read_retry_millis(attempt: u32) -> u64 {
    if attempt == 0 { 250 } else if attempt == 1 { 500 } else if attempt == 2 { 1000 } else { 2000 }
}

pub open spec fn provision_cold_entry_result<P, W, E>(
    observed: ColdEntryObservation<P, W, E>,
    attempt: u32,
    action: ColdEntryAction<P, W>,
) -> bool {
    &&& (action matches ColdEntryAction::ReadParentAndWorkspace) <==> (
        observed matches ColdEntryObservation::Gate(kind, phase)
            && kind is ProvisionSandbox
            && phase is Executing)
    &&& (action matches ColdEntryAction::LoseCustody) <==> (
        observed matches ColdEntryObservation::ParentRead(Ok(None))
        || (observed matches ColdEntryObservation::Gate(kind, phase)
            && !(kind is ProvisionSandbox && phase is Executing)))
    &&& (action == ColdEntryAction::RetryAfterMillis(cold_read_retry_millis(attempt))) <==> (
        observed matches ColdEntryObservation::ParentRead(read) && read is Err)
    &&& forall|parent: P, workspace: W|
        action == ColdEntryAction::Continue(parent, workspace) <==>
            observed == ColdEntryObservation::ParentRead(Ok(Some((parent, workspace))))
}

}

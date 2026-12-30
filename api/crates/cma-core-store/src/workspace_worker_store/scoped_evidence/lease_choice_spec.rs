verus! {

pub open spec fn workspace_creation_read<T>(probe: Probe, operation: Option<T>, read: CreationRead<T>) -> bool {
    match read {
        CreationRead::Start => probe is Start && operation.is_none(),
        CreationRead::Decode(value) => probe is Decode && operation == Some(value),
        CreationRead::Decline => !(probe is Start && operation.is_none())
            && !(probe is Decode && operation.is_some()),
    }
}

pub open spec fn workspace_creation_id(workspace: &str, plan: CreationId) -> bool {
    plan.prefix@ == "workspace:"@ && plan.workspace@ == workspace@ && plan.suffix@ == ":create"@
}

pub open spec fn workspace_creation_result(
    plan: LeasePlan, incumbent: Option<ActiveOpLease>, result: Result<Option<ActiveOpLease>, ()>,
) -> bool {
    result == (match plan {
        LeasePlan::Replace(lease) => Ok(Some(lease)),
        LeasePlan::Resume => if incumbent.is_some() { Ok(incumbent) } else { Err(()) },
        LeasePlan::Decline => Ok(None),
        _ => Err(()),
    })
}

pub open spec fn workspace_removal_result(plan: LeasePlan, outcome: Result<Option<ActiveOpLease>, ()>) -> bool {
    outcome == (match plan {
        LeasePlan::Replace(lease) | LeasePlan::Restart(lease) => Ok(Some(lease)),
        LeasePlan::Decline => Ok(None),
        _ => Err(()),
    })
}

}

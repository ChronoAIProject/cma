verus! {

pub open spec fn operation_parent_identity_rule(sandbox: &str, owner: &str, parent: Option<(&str, &str)>, result: bool) -> bool {
    result <==> parent is Some && (sandbox@, owner@) == ((parent->Some_0).0@, (parent->Some_0).1@)
}

pub open spec fn operation_parent_rule<C, T, O>(
    status: SandboxStatus, checkpoint: Option<&C>, claim: Option<&T>, operation: Option<&O>,
    result: ParentPlan,
) -> bool {
    let changing = status is Pausing || status is Reviving || status is Rotating;
    let blocked = status is Retired || status is Retiring || status is Provisioning || status is Failed;
    let eligible = checkpoint is None && claim is None;
    match result {
        ParentPlan::Checkpoint => checkpoint is Some,
        ParentPlan::Conflict => checkpoint is None && (blocked || claim is Some && !(status is Active)),
        ParentPlan::Corrupt => eligible && changing && operation is None,
        ParentPlan::Queue => eligible && (status is Paused || changing && operation is Some),
        ParentPlan::Enter => checkpoint is None && status is Active,
    }
}

}

verus! {

pub open spec fn credential_retirement_scope(
    state: &BindingState,
    work: BindingWork,
    current: &SandboxId,
    previous: Option<(&SandboxId, bool)>,
    id: &SandboxId,
    allowed: bool,
) -> bool {
    allowed == (
        (*state is Retired && work is RetireCurrentSandbox && id.0@ == current.0@)
        || (work is RetirePreviousSandbox && match previous {
            Some((old_id, retire_sandbox)) => retire_sandbox && id.0@ == old_id.0@,
            None => false,
        })
    )
}

}

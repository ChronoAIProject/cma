verus! {

pub open spec fn pause_ends_rule(resource: &OperationResource, kind: MajorOpKind, phase: OpExecPhase, ends: bool) -> bool {
    ends <==> resource is Sandbox && kind is PauseSandbox && phase is Executing
}

/// A late answer has one value.
#[verifier::prophetic]
pub open spec fn one_late<T, F: FnOnce() -> T>(late: F) -> bool {
    forall |left: T, right: T| #[trigger] late.ensures((), left) && #[trigger] late.ensures((), right) ==> left == right
}

#[verifier::prophetic]
pub open spec fn pause_cancelled_rule<F: FnOnce() -> bool>(
    resource: &OperationResource, kind: MajorOpKind, proved: F, cancelled: bool,
) -> bool {
    cancelled <==> resource is Sandbox && kind is PauseSandbox && proved.ensures((), true)
}

pub open spec fn returned_agent_rule<T, D>(
    status: AgentStatus, stored: Option<u64>, generation: u64, turn: Option<T>, timeout: Option<D>, returns: bool,
) -> bool {
    returns <==> status is Paused && stored == Some(generation) && turn is None && timeout is None
}

pub open spec fn command_wake_rule(released: u64, wakes: bool) -> bool {
    wakes <==> released != 0
}

}

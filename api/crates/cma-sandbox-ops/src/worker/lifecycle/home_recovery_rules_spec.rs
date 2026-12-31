verus! {
pub open spec fn revive_home_authority_rule(
    status: SandboxStatus, claim: &str, sandbox: &str, reserved: u64,
    generation: u64, high_water: u64, occupied: bool, result: bool,
) -> bool {
    result <==> (status is Reviving && !occupied && claim@ == sandbox@
        && reserved == generation && high_water == generation)
}

pub open spec fn retained_scope_read_rule<R, S>(
    resume: bool, read_resume: R, read_suspend: S, result: RetainedScopeRead<R, S>,
) -> bool {
    match result {
        RetainedScopeRead::Resume(read) => resume && read == read_resume,
        RetainedScopeRead::Suspend(read) => !resume && read == read_suspend,
    }
}

pub open spec fn retained_transition_action_rule<P>(
    resume: bool, permit: Option<P>, result: RetainedTransitionAction<P>,
) -> bool {
    match result {
        RetainedTransitionAction::Replay(original) => permit == Some(original),
        RetainedTransitionAction::Resume => permit is None && resume,
        RetainedTransitionAction::Suspend => permit is None && !resume,
    }
}

pub open spec fn revive_receiver_eligible_rule(
    kind: MajorOpKind, phase: OpExecPhase, target: &QuiescenceTarget, result: bool,
) -> bool {
    result <==> kind is ReviveSandbox && phase is Executing && target is Allocation
}

pub open spec fn revive_receiver_receipt_rule(
    operation: &str, accepted: &str, previous_boot: Option<&str>,
    observed_boot: &str, result: bool,
) -> bool {
    result <==> operation@ == accepted@
        && !(previous_boot matches Some(old) && old@ == observed_boot@)
}

pub open spec fn revive_receiver_binding_rule(
    expected_runtime: &str, generation: u64, expected_boot: &str,
    runtime: &str, bound_generation: Option<u64>, boot: Option<&str>, result: bool,
) -> bool {
    result <==> (boot matches Some(id)
        && (runtime@, bound_generation, id@) == (expected_runtime@, Some(generation), expected_boot@))
}
}

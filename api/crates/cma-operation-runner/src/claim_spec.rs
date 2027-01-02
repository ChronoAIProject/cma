verus! {

/// A missing lease may be created only when no preparation or earlier work
/// claim exists. An existing field is decoded unless its binding disagrees.
pub open spec fn workspace_probe_result(input: WorkspaceProbe, result: Probe) -> bool {
    let first_preparation = input.preparing && input.attempts == 0
        && !input.resolved_commit_present && !input.prepare_recovery_present;
    let first_unbound_work = match input.custody {
        ProbeCustody::Memory { work_lease_present, next_work_fence } =>
            !work_lease_present && next_work_fence == 1,
        ProbeCustody::Mongo { staged_work_fence, binding_matches } =>
            staged_work_fence == 1 && binding_matches is None,
    };
    let binding_permits_decode = match input.custody {
        ProbeCustody::Memory { .. } => true,
        ProbeCustody::Mongo { binding_matches, .. } =>
            binding_matches is None || binding_matches == Some(true),
    };
    let start = !input.operation_present && first_preparation && first_unbound_work;
    let decode = input.operation_present && binding_permits_decode;
    (result is Start <==> start)
        && (result is Decode <==> decode)
        && (result is Decline <==> !start && !decode)
}

/// For an unbound lease the exact admission values are the authority. Compare
/// the mathematical difference to the supplied budget, so overflow cannot
/// masquerade as a valid deadline.
pub open spec fn admission_shape(input: WorkspaceClaim<'_>) -> bool {
    match input.custody {
        ClaimCustody::MongoUnbound {
            executing, admitted_fence_present, deadline_at_ms, budget_ms,
        } => input.incumbent_holder@ == "workspace-admission"@
            && executing && !admitted_fence_present
            && deadline_at_ms as int == input.lease_until_ms as int + budget_ms as int,
        _ => true,
    }
}

/// A successful action always belongs to the decoded CreateWorkspace lease.
/// The store selects the live-holder policy and the unbound admission gate.
pub open spec fn workspace_claim_result(input: WorkspaceClaim<'_>, result: Action) -> bool {
    let eligible = input.expected_kind && admission_shape(input);
    let expired = input.lease_until_ms <= input.now_ms;
    let same = input.incumbent_holder@ == input.requesting_holder@;
    let resume = eligible && !expired && same && input.custody is Memory;
    let reacquire = eligible && expired && same;
    let transfer = eligible && expired && !same;
    (result is Resume <==> resume)
        && (result is Reacquire <==> reacquire)
        && (result is Transfer <==> transfer)
        && (result is Decline <==> !resume && !reacquire && !transfer)
}

/// The actual stored lease decodes to one lease or one error.
#[verifier::prophetic]
pub open spec fn single_removal_answer<T, L, E, D: FnOnce(T) -> Result<L, E>>(
    raw: T, decode: D,
) -> bool {
    forall |first: Result<L, E>, second: Result<L, E>|
        #[trigger] decode.ensures((raw,), first) && #[trigger] decode.ensures((raw,), second)
        ==> first == second
}

/// Only an observed removal with no conflicting binding needs a decoder.
#[verifier::prophetic]
pub open spec fn removal_decoder_ready<T, L, E, D: FnOnce(T) -> Result<L, E>>(
    raw: Option<T>, binding_matches: Option<bool>, decode: D,
) -> bool {
    match raw {
        Some(value) if binding_matches != Some(false) =>
            decode.requires((value,)) && single_removal_answer(value, decode),
        _ => true,
    }
}

#[verifier::prophetic]
pub open spec fn removal_decode_result<T, L, E, D: FnOnce(T) -> Result<L, E>>(
    raw: Option<T>, binding_matches: Option<bool>, decode: D, result: Result<Option<L>, E>,
) -> bool {
    match raw {
        Some(value) if binding_matches != Some(false) => match result {
            Ok(Some(lease)) => decode.ensures((value,), Ok(lease)),
            Err(error) => decode.ensures((value,), Err(error)),
            Ok(None) => false,
        },
        _ => result == Ok(None),
    }
}

}

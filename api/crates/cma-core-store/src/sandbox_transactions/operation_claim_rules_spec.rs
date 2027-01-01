verus! {

/// The check of this one value has at most one result, with its answer or its error.
#[verifier::prophetic]
pub open spec fn one_result_of<A, T, F: FnOnce(A) -> T>(check: F, value: A) -> bool {
    forall|one: T, other: T| #[trigger] check.ensures((value,), one) && #[trigger] check.ensures((value,), other) ==> one == other
}

pub open spec fn claim_policy_rule(policy: ClaimPolicy, holder: &str, member: &str, admitted: bool) -> bool {
    match policy {
        ClaimPolicy::Expired => admitted,
        ClaimPolicy::TerminatedOwner => admitted <==> member@ != holder@,
        ClaimPolicy::Unclaimed => admitted <==> holder@ == "unclaimed"@ && member@ != holder@,
    }
}

pub open spec fn claim_custody_rule(
    holder: &str, member: &str, held_epoch: u64, epoch: u64, admitted: bool,
) -> bool {
    &&& admitted ==> member@.len() > 0
    &&& member@.len() > 0 && member@ == holder@ ==> (admitted <==> epoch == held_epoch)
    &&& member@.len() > 0 && member@ != holder@ ==> (admitted <==> epoch > held_epoch)
}

pub open spec fn claim_cutoff_rule(policy: ClaimPolicy, now_ms: i64, cutoff: Option<i64>) -> bool {
    &&& policy is Expired ==> cutoff == Some(now_ms)
    &&& !(policy is Expired) ==> cutoff is None
}

pub open spec fn claim_termination_rule(
    policy: ClaimPolicy, holder: &str, holder_read: Option<&str>,
) -> bool {
    &&& (holder_read is Some) == (policy is TerminatedOwner)
    &&& holder_read matches Some(read) ==> read@ == holder@
}

pub open spec fn claim_death_rule<R>(policy: ClaimPolicy, ended: Option<R>, witnessed: bool) -> bool {
    witnessed <==> (policy is TerminatedOwner ==> ended is Some)
}

pub open spec fn claim_next_rule(result: PhaseResult, next: PhaseNext) -> bool {
    if result is StartFailed { next is Refuse } else { super::phase_write_rules::phase_next_rule(result, next) }
}

pub open spec fn named_member_rule(member: &str, named: Option<&str>) -> bool {
    &&& (named is Some) == (member@.len() > 0)
    &&& named matches Some(name) ==> name@ == member@
}

pub open spec fn lease_claim_rule(holder: &str, member: &str, claim: LeaseClaim) -> bool {
    (claim is Reacquire) == (member@ == holder@)
}

#[verifier::prophetic]
pub open spec fn claimed_epoch_rule<E, F: FnOnce(u64) -> Result<u64, E>>(
    held_epoch: u64, holder: &str, member: &str, epoch: u64, after_reservations: F,
    claimed: Result<u64, E>,
) -> bool {
    if held_epoch == 0 {
        claimed == Ok::<u64, E>(0)
    } else if member@ == holder@ {
        claimed == Ok::<u64, E>(epoch)
    } else {
        after_reservations.ensures((epoch,), claimed)
    }
}

pub open spec fn claimed_fence_rule<T>(
    outcome: PreemptionOutcome, fence: u64, successor: T, result: Result<Confirmed<T>, OtherFence>,
) -> bool {
    match outcome {
        PreemptionOutcome::Applied { fence: written } => {
            &&& written == fence ==> result == Ok::<Confirmed<T>, OtherFence>(Confirmed::Applied(successor))
            &&& written != fence ==> result is Err
        },
        PreemptionOutcome::StaleFence => result == Ok::<Confirmed<T>, OtherFence>(Confirmed::StaleFence),
        PreemptionOutcome::Superseded => result == Ok::<Confirmed<T>, OtherFence>(Confirmed::Superseded),
    }
}

pub open spec fn renewed_until_rule(
    phase: OpExecPhase, renewed_ms: i64, held_ms: i64, deadline_ms: i64, until: Option<i64>,
) -> bool {
    let bounded = if phase is Executing && deadline_ms < renewed_ms { deadline_ms } else { renewed_ms };
    match until {
        Some(until) => until == bounded && held_ms < until,
        None => bounded <= held_ms,
    }
}

#[verifier::prophetic]
pub open spec fn confirmed_renewal_rule(
    stored: Option<OperationContext>, expected: &OperationContext, confirmed: Option<OperationContext>,
) -> bool {
    match (stored, confirmed) {
        (Some(stored), Some(renewal)) => renewal == stored
            && call_ensures(OperationContext::renews_receiver_operation, (&stored, expected), true),
        (Some(stored), None) => call_ensures(OperationContext::renews_receiver_operation, (&stored, expected), false),
        (None, confirmed) => confirmed is None,
    }
}

pub open spec fn renewal_retry_rule(
    outcome: &Confirmed<()>, phase: OpExecPhase, retry: Option<OpExecPhase>,
) -> bool {
    &&& retry is Some <==> *outcome is Superseded && phase is Executing
    &&& retry matches Some(next) ==> next is FencingRollback
}

pub open spec fn lease_release_rule(resource: &OperationResource, holder: &str, admitted: bool) -> bool {
    admitted <==> *resource is Sandbox && holder@.len() > 0
}

pub open spec fn released_phases_rule(phase: OpExecPhase, phases: Seq<OpExecPhase>) -> bool {
    &&& phase is Executing ==> phases =~= seq![OpExecPhase::Executing, OpExecPhase::FencingRollback]
    &&& phase is FencingRollback ==> phases =~= seq![OpExecPhase::FencingRollback]
}

pub open spec fn lost_issuance_rule(
    lost: LostIssuance, kind: MajorOpKind, phase: OpExecPhase, fence: u64, origin: u64, admitted: bool,
) -> bool {
    &&& admitted ==> phase is Executing && (kind is ProvisionSandbox || kind is ClaimPreparedSandbox)
    &&& lost is Predecessor && phase is Executing
        ==> (admitted <==> kind is ClaimPreparedSandbox && origin < fence)
    &&& lost is Settled && phase is Executing
        ==> (admitted <==> kind is ProvisionSandbox || kind is ClaimPreparedSandbox)
}

} // verus!

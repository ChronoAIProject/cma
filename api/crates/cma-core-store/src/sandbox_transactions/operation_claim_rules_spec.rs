verus! {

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
pub open spec fn confirmed_renewal_rule<R, F: FnOnce(&R) -> bool>(
    stored: R, stored_ms: i64, renewed_ms: i64, same: F, confirmed: Option<R>,
) -> bool {
    match confirmed {
        Some(renewal) => renewal == stored && same.ensures((&stored,), true) && renewed_ms <= stored_ms,
        None => same.ensures((&stored,), false) || stored_ms < renewed_ms,
    }
}

pub open spec fn renewal_retry_rule(
    outcome: &Confirmed<()>, phase: OpExecPhase, retry: Option<OpExecPhase>,
) -> bool {
    &&& retry is Some <==> *outcome is Superseded && phase is Executing
    &&& retry matches Some(next) ==> next is FencingRollback
}

pub open spec fn lease_release_rule(is_sandbox: bool, holder: &str, admitted: bool) -> bool {
    admitted <==> is_sandbox && holder@.len() > 0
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

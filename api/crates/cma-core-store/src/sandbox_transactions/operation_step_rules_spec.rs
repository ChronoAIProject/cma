use crate::operation_rules::displaced_lease_rules::displaced_lease_rule;
use super::operation_claim_rules::{claim_cutoff_rule, renewed_until_rule};

verus! {

pub open spec fn member_end_rule(member: &str, end: Option<MemberEnd<'_>>) -> bool {
    match end {
        None => member@.len() == 0,
        Some(end) => {
            &&& member@.len() > 0 && end.member@ == member@
            &&& end.ended_by@ == "terminated_by_incarnation"@ && end.text_type@ == "string"@ && end.expired@ == "expires_at"@
        },
    }
}

pub open spec fn owned_renewal_step_rule(facts: &RenewalFacts, step: RenewalStep) -> bool {
    let renewed_ms = facts.renewed_ms->Some_0->Some_0;
    if facts.renewed_ms is None {
        step is ReadTime
    } else if facts.renewed_ms->Some_0 is None {
        step is Mismatch
    } else if renewed_until_rule(facts.phase, renewed_ms, facts.held_ms, facts.deadline_ms, None) {
        step is AtDeadline
    } else {
        match facts.written {
            None => step matches RenewalStep::Write(until) && renewed_until_rule(facts.phase, renewed_ms, facts.held_ms, facts.deadline_ms, Some(until)),
            Some(written) => if written {
                step matches RenewalStep::ReadBack(until) && renewed_until_rule(facts.phase, renewed_ms, facts.held_ms, facts.deadline_ms, Some(until))
            } else {
                step is Mismatch
            },
        }
    }
}

pub open spec fn lost_dispatch_step_rule<K, U>(admitted: bool, written: Option<Result<K, U>>, step: LostDispatchStep<K, U>) -> bool {
    if !admitted {
        step is Superseded
    } else {
        match written {
            None => step is Write,
            Some(Ok(known)) => step == LostDispatchStep::<K, U>::Answer(known),
            Some(Err(unknown)) => step == LostDispatchStep::<K, U>::ReadBack(unknown),
        }
    }
}

pub open spec fn claim_run_rule<E>(policy_admits: bool, custody_admitted: bool, attempts: usize, aborted: Option<E>, run: ClaimRun<E>) -> bool {
    if !policy_admits {
        run is Superseded
    } else if !custody_admitted {
        run is InvalidCustody
    } else if attempts >= 5 && aborted is Some {
        run == ClaimRun::GiveUp(aborted->Some_0)
    } else {
        run == ClaimRun::<E>::Attempt { repeated: attempts > 0 }
    }
}

pub open spec fn held_sandbox_lease_rule(
    sandbox: &str, shard: u16, status: &str, lease: &LeaseObservation<'_>, fence: i64, held: HeldSandboxLease<'_>,
) -> bool {
    held.shard == shard && held.status@ == status@ && displaced_lease_rule(sandbox, lease, fence, held.lease)
}

pub open spec fn claimable_lease_rule(policy: ClaimPolicy, lease_until_ms: i64, now_ms: i64, claimable: ClaimableLease) -> bool {
    &&& claimable.until_ms == lease_until_ms && claim_cutoff_rule(policy, now_ms, claimable.ended_by_ms)
    &&& claimable.retry_at@ == "op_retry_at_ms"@ && claimable.retry_by_ms == now_ms
}

pub open spec fn claim_successor_rule<L, E>(lease: Option<L>, epoch: Result<u64, E>, parts: Result<(L, u64), NoSuccessor<E>>) -> bool {
    match lease {
        None => parts == Err::<(L, u64), NoSuccessor<E>>(NoSuccessor::Lease),
        Some(lease) => match epoch {
            Err(error) => parts == Err::<(L, u64), NoSuccessor<E>>(NoSuccessor::Epoch(error)),
            Ok(epoch) => parts == Ok::<(L, u64), NoSuccessor<E>>((lease, epoch)),
        },
    }
}

pub open spec fn handed_result_rule(named: bool, same: bool, kept: bool) -> bool {
    kept <==> named && same
}

}

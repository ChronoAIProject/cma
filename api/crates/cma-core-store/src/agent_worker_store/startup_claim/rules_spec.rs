verus! {

pub open spec fn startup_access_rule(
    startup: &StoredStartup<'_>, now_ms: i64, member: &str, unclaimed: &str, access: ClaimAccess,
) -> bool {
    let named = startup.kind is StartAgent && startup.id@ != ""@;
    let ended = startup.until_ms <= now_ms;
    let other = startup.owner@ != member@ && startup.owner@ != unclaimed@ && startup.owner@ != ""@;
    match access {
        ClaimAccess::Refused => !named || !ended && !other,
        ClaimAccess::Expired => named && ended,
        ClaimAccess::EndedMember => named && !ended && other,
    }
}

pub open spec fn startup_candidate_rule(placed: bool, asks: &ClaimMember<'_>, protocol: u32, unclaimed: &str, accepted: bool) -> bool {
    accepted <==> placed && crate::agent_worker_store::skill_claim::rules::skill_member_rule(*asks, protocol, unclaimed, true)
}

pub open spec fn startup_holder_rule(
    owner: &str, member: &str, unclaimed: &str, base_commit: &str, custody: ClaimCustody,
) -> bool {
    match custody {
        ClaimCustody::First => owner@ == unclaimed@ && base_commit@ != ""@,
        ClaimCustody::Waited => owner@ == unclaimed@ && base_commit@ == ""@,
        ClaimCustody::Own => owner@ != unclaimed@ && owner@ == member@,
        ClaimCustody::Other => owner@ != unclaimed@ && owner@ != member@,
    }
}

#[verifier::prophetic]
pub open spec fn startup_observation_rule<L, F: FnOnce(&L, &L) -> bool>(
    first: Option<(&L, i64)>, stored: &L, custody: ClaimCustody, now_ms: i64, equal: F, same: bool,
) -> bool {
    match first {
        None => same,
        Some((first, deadline_ms)) => {
            let in_time = custody is Waited || now_ms < deadline_ms;
            if same {
                equal.ensures((first, stored), true) && in_time
            } else {
                equal.ensures((first, stored), false) || !in_time
            }
        },
    }
}

pub open spec fn startup_retry_rule(retry: bool, untouched: bool, base_commit: &str, admitted: bool) -> bool {
    admitted <==> (retry ==> untouched && base_commit@ == ""@)
}

pub open spec fn first_startup_command_rule(has_command: bool, pending: bool, waits: bool) -> bool {
    waits <==> (has_command ==> pending)
}

pub open spec fn unstarted_worktree_rule(status: WorktreeStatus, unstarted: bool) -> bool {
    unstarted <==> status is Creating
}

pub open spec fn assigned_terms_rule(
    lease: &UnclaimedLease, now_ms: i64, duration_ms: i64, budget_ms: Option<i64>,
    terms: Result<(i64, i64), AssignRefusal>,
) -> bool {
    let admitted = lease.fence != 0 && lease.fence == lease.origin && lease.phase is Executing;
    match terms {
        Ok((until_ms, deadline_ms)) => {
            &&& admitted && until_ms as int == now_ms + duration_ms
            &&& match budget_ms {
                None => deadline_ms == lease.deadline_ms,
                Some(budget_ms) => deadline_ms as int == now_ms + budget_ms,
            }
        },
        Err(AssignRefusal::NotAdmitted) => !admitted,
        Err(AssignRefusal::Lease) => admitted && !(i64::MIN <= now_ms + duration_ms <= i64::MAX),
        Err(AssignRefusal::Deadline) => {
            &&& admitted
            &&& (budget_ms matches Some(budget_ms) && !(i64::MIN <= now_ms + budget_ms <= i64::MAX))
        },
    }
}

pub open spec fn startup_preemption_rule(outcome: PreemptionOutcome, fence: u64, taken: bool) -> bool {
    taken <==> outcome == (PreemptionOutcome::Applied { fence })
}

}

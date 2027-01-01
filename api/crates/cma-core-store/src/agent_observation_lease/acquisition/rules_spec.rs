verus! {

pub open spec fn observer_delay_rule(attempt: usize, delay: Option<u64>) -> bool {
    delay == if attempt == 0 { None::<u64> }
        else if attempt == 1 { Some(10u64) }
        else if attempt == 2 { Some(20u64) }
        else if attempt == 3 { Some(40u64) }
        else { Some(80u64) }
}

pub open spec fn observer_late_rule(timed_out: bool, past: bool, late: bool) -> bool {
    late == (timed_out || past)
}

pub open spec fn observer_winner_rule(
    lease: &LeaseFacts, created_at: &str, membership: &Membership, result: Result<bool, LeaseRefusal>,
) -> bool {
    if lease.created_at@ != created_at@ {
        result == Err::<bool, LeaseRefusal>(LeaseRefusal::Incarnation)
    } else {
        &&& result is Ok
        &&& result->Ok_0 <==> lease.expires > membership.now_ms
            && !crate::agent_observation_lease::custody_rules::serving_member_rule(membership, lease.instance_id, None)
    }
}

pub open spec fn observer_members_rule<T>(holder: Option<T>, instance: T, members: Option<(T, T)>) -> bool {
    members == match holder {
        Some(holder) => Some((holder, instance)),
        None => None::<(T, T)>,
    }
}

pub open spec fn observer_repeat_rule(failure: AcquisitionFailure, repeats: bool) -> bool {
    repeats == (failure is Aborted)
}

pub open spec fn observer_commit_rule<T, E>(outcome: CommitResolution<E>, row: T, result: Result<Option<T>, E>) -> bool {
    result == match outcome {
        CommitResolution::Committed => Ok::<Option<T>, E>(Some(row)),
        CommitResolution::Retry(_) => Ok::<Option<T>, E>(None),
        CommitResolution::Unknown(error) => Err::<Option<T>, E>(error),
        CommitResolution::Failed(error) => Err::<Option<T>, E>(error),
    }
}

pub open spec fn observer_start_rule(stored: bool, replaces: bool, start: CustodyStart) -> bool {
    &&& (start is Use) == stored
    &&& (start is Create) == (!stored && !replaces)
    &&& (start is Disappeared) == (!stored && replaces)
}

pub open spec fn observer_claim_rule(stored: &str, created_at: &str, epoch: u64, fits: bool) -> bool {
    fits == (stored@ == created_at@ && epoch < i64::MAX)
}

pub open spec fn observer_use_rule(live: bool, named: bool, step: CustodyUse) -> bool {
    &&& (step is Acquire) == !live
    &&& (step is AskHolder) == (live && named)
    &&& (step is Keep) == (live && !named)
}

pub open spec fn observer_holder_rule(serving: Option<bool>, step: HolderStep) -> bool {
    &&& (step is Keep) == (serving == Some(true))
    &&& (step is Fence) == (serving == Some(false))
    &&& (step is Absent) == (serving is None)
}

pub open spec fn observer_state_rule(serving: Option<bool>, needed: bool, same: bool) -> bool {
    same == (serving == Some(needed))
}

pub open spec fn observer_protocol_rule(protocol: u32, own: u32, supported: bool) -> bool {
    supported == (protocol == own)
}

pub open spec fn observer_serves_rule(live: bool, draining: bool, serves: bool) -> bool {
    serves == (live && !draining)
}

pub open spec fn observer_fence_rule(serving: bool, fence: (MemberFence, &'static str)) -> bool {
    if serving {
        fence.0 is Destination && fence.1@ == "observation_takeover_destination"@
    } else {
        fence.0 is Source && fence.1@ == "observation_takeover_source"@
    }
}

pub open spec fn observer_fenced_rule(matched: u64, fenced: bool) -> bool {
    fenced == (matched == 1)
}

pub open spec fn observer_cadence_rule(takeover: bool, cadence: Cadence) -> bool {
    (cadence is Refresh) == takeover
}

pub open spec fn observation_acquisition_epoch_rule(previous: u64, next: Option<u64>) -> bool {
    match next {
        Some(epoch) => epoch as int == previous + 1 && epoch <= i64::MAX,
        None => previous >= i64::MAX,
    }
}

pub open spec fn observation_acquisition_postimage_rule(
    actual: &AcquisitionIdentity<'_>, expected: &AcquisitionIdentity<'_>, round: &str, exact: bool,
) -> bool {
    exact <==> actual.agent@ == expected.agent@
        && actual.created_at@ == expected.created_at@
        && actual.holder@ == expected.holder@
        && actual.epoch == expected.epoch
        && round@.len() == 0
}

pub open spec fn observation_acquisition_clock_rule(now: i64, previous_refresh: i64, expires: i64, refresh: i64, duration: i64, exact: bool) -> bool {
    let floor = now as int + 1000;
    let later = if floor >= previous_refresh { floor } else { previous_refresh as int };
    exact <==> expires as int == now as int + duration as int && refresh as int == later
}

} // verus!

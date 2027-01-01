use crate::ownership::exact_owner_rule;

verus! {

pub open spec fn maintenance_lease_live_rule(expires_ms: i64, sample_ms: i64, live: bool) -> bool {
    live <==> sample_ms < expires_ms
}

pub open spec fn maintenance_resume_owner_rule(previous: Refusal, resume: bool) -> bool {
    resume <==> previous is OwnerMissing
}

pub open spec fn maintenance_claim_invitation_rule(epoch: u64, invitation: bool) -> bool {
    invitation <==> epoch == 0
}

pub open spec fn maintenance_invitation_reply_rule(status: u16, reread: bool) -> bool {
    reread <==> status == 204 || status == 503
}

pub open spec fn maintenance_runtime_matches_rule(retained: Option<&str>, handle: &str, accepted: bool) -> bool {
    accepted <==> (retained matches Some(runtime) && runtime@ == handle@)
}

pub open spec fn maintenance_reply_owner_rule(
    agent: &str, member: &str, sent: OwnerStamp<'_>, received: OwnerStamp<'_>, valid: bool,
) -> bool {
    valid <==> received.0@ == agent@ && received.1@ == member@
        && (sent.2 == 0 || exact_owner_rule(sent, Some(received), true))
}

pub open spec fn maintenance_member_progress_rule(before: u32, observed: Option<u32>, progress: bool) -> bool {
    progress <==> observed is None || (observed matches Some(current) && current < before)
}

pub open spec fn maintenance_wait_refusal_rule(draining: bool, refusal: Refusal) -> bool {
    if draining { refusal is OwnerMemberUnavailable } else { refusal is OwnerMissing }
}

pub open spec fn maintenance_reply_capacity_rule(limit: usize, buffered: usize, chunk: usize, fits: bool) -> bool {
    fits <==> chunk == 0 || buffered as int + chunk as int <= limit as int
}

pub open spec fn maintenance_request_capacity_rule(limit: usize, encoded: usize, fits: bool) -> bool {
    fits <==> encoded <= limit
}

pub open spec fn maintenance_settings_resolution_rule<T>(
    observed: &Result<T, Refusal>, resolution: &SettingsOwnerResolution<T>,
) -> bool {
    match resolution {
        SettingsOwnerResolution::Destination(retained) => observed matches Ok(original) && retained == original,
        SettingsOwnerResolution::Missing => observed matches Err(Refusal::OwnerMissing),
        SettingsOwnerResolution::Refuse(refusal) =>
            (observed matches Err(original) && refusal == original) && !(*refusal is OwnerMissing),
    }
}

pub open spec fn maintenance_missing_agent_rule(owned_before: bool, prepared: bool) -> bool {
    prepared <==> !owned_before
}

pub open spec fn maintenance_exchange_rule<T, E, Timeout>(
    observed: &Result<Result<T, (E, Refusal)>, Timeout>, outcome: &MaintenanceExchange<T, E>,
) -> bool {
    match outcome {
        MaintenanceExchange::Reply(retained) =>
            observed matches Ok(Ok(reply)) && retained == reply,
        MaintenanceExchange::Refusal(error, reason) =>
            observed matches Ok(Err((original, refusal))) && error == original && reason == refusal,
        MaintenanceExchange::Deadline => observed is Err,
    }
}

pub open spec fn maintenance_draining_member_rule(
    draining: bool, expires_ms: i64, sample_ms: i64, wait: bool,
) -> bool {
    wait <==> draining && sample_ms < expires_ms
}


pub open spec fn maintenance_missing_owner(previous: Refusal) -> bool {
    maintenance_resume_owner_rule(previous, true)
}

#[verifier::prophetic]
pub open spec fn maintenance_resume_current_owner_rule<R: FnOnce() -> bool>(
    previous: Refusal, ready: R, resume: bool,
) -> bool {
    if maintenance_missing_owner(previous) {
        ready.ensures((), resume)
    } else {
        !resume
    }
}

#[verifier::prophetic]
pub open spec fn maintenance_sample_progress_rule<R: FnOnce() -> Option<u32>>(
    current: bool, draining: Option<u32>, observe_member: R, progress: bool,
) -> bool {
    if current {
        match draining {
            None => progress,
            Some(before) => exists |current: Option<u32>| #[trigger] observe_member.ensures((), current)
                && maintenance_member_progress_rule(before, current, progress),
        }
    } else {
        !progress
    }
}


#[verifier::prophetic]
pub open spec fn maintenance_ready_one_answer<R: FnOnce() -> bool>(
    previous: Refusal, read: R,
) -> bool {
    maintenance_missing_owner(previous) ==> maintenance_observation_answers_once(read)
}

#[verifier::prophetic]
pub open spec fn maintenance_sample_one_answer<R: FnOnce() -> Option<u32>>(
    current: bool, draining: Option<u32>, read: R,
) -> bool {
    current && draining.is_some() ==> maintenance_observation_answers_once(read)
}

#[verifier::prophetic]
pub open spec fn maintenance_observation_answers_once<T, R: FnOnce() -> T>(read: R) -> bool {
    &&& read.requires(())
    &&& exists |answer: T| #[trigger] read.ensures((), answer)
    &&& forall |first: T, second: T|
        #[trigger] read.ensures((), first) && #[trigger] read.ensures((), second)
            ==> first == second
}
pub open spec fn maintenance_member_index_rule(
    addressed: &str, members: Seq<(&str, i64, bool)>, result: Option<usize>,
) -> bool {
    match result {
        Some(index) => index < members.len() && members[index as int].0@ == addressed@
            && (forall |i: int| 0 <= i < index ==> (#[trigger] members[i]).0@ != addressed@),
        None => forall |i: int| 0 <= i < members.len() ==> (#[trigger] members[i]).0@ != addressed@,
    }
}

pub open spec fn maintenance_draining_owner_rule(
    addressed: &str, at: i64, members: Seq<(&str, i64, bool)>, result: Option<usize>,
) -> bool {
    match result {
        Some(index) => maintenance_member_index_rule(addressed, members, Some(index))
            && maintenance_draining_member_rule(members[index as int].2, members[index as int].1, at, true),
        None => maintenance_member_index_rule(addressed, members, None)
            || (exists |index: usize| #[trigger] maintenance_member_index_rule(addressed, members, Some(index))
                && !maintenance_draining_member_rule(members[index as int].2, members[index as int].1, at, true)),
    }
}

}

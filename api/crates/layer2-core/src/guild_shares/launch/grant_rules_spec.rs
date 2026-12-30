verus! {

pub open spec fn grant_binding_result(grant: GrantBinding, share: GrantBinding, share_active: bool, result: bool) -> bool {
    let foreign = grant.owner@ != share.owner@
        || grant.workspace@ != share.workspace@
        || grant.share@ != share.share@
        || grant.agent@ != share.agent@
        || grant.version != share.version;
    !result == (foreign || !share_active)
}

pub open spec fn grant_question_state_result(active: bool, exhausted_end: Option<bool>, result: bool) -> bool {
    &&& active ==> result == (exhausted_end is None)
    &&& !active ==> result == (exhausted_end == Some(true))
}

pub open spec fn grant_start_gate_result(covered: bool, expired: bool, used_total: u64, total_limit: u32, result: StartGate) -> bool {
    &&& (result is NotCovered) == !covered
    &&& (result is Expired) == (covered && expired)
    &&& (result is TotalLimitReached) == (covered && !expired && used_total >= total_limit)
    &&& (result is Continue) == (covered && !expired && used_total < total_limit)
}

pub open spec fn grant_count_result(used_total: u64, used_today: u64, daily_limit: u32, result: CountStart) -> bool {
    &&& (result is DailyLimitReached) == (used_today >= daily_limit)
    &&& (result is Counted) == (used_today < daily_limit)
    &&& match result {
        CountStart::Counted { total, daily } => total as int == used_total as int + 1 && daily as int == used_today as int + 1,
        _ => true
    }
}

pub open spec fn grant_usage_day_result(stored_day: &str, current_day: &str, used_today: u64, result: u64) -> bool {
    &&& stored_day@ == current_day@ ==> result == used_today
    &&& stored_day@ != current_day@ ==> result == 0
}


pub open spec fn command_binding_result(grant: CommandGrant, evidence: CommandEvidence, result: bool) -> bool {
    let same = |value: Option<&str>, expected: &str| match value {
        Some(value) => value@ == expected@,
        None => false,
    };
    let foreign = !same(evidence.grant_id, grant.id)
        || evidence.agent@ != grant.agent@
        || !same(evidence.person_owner, grant.owner)
        || !same(evidence.direct_api_actor, grant.owner);
    let wrong_authority = evidence.policy_revision != 1
        || evidence.grant_revision != Some(grant.mapping_version)
        || evidence.replay_principal_present;
    let wrong_provenance = !evidence.api_source || evidence.continuation_present;
    result == !(foreign || wrong_authority || wrong_provenance)
}

pub open spec fn grant_message_result(appends: bool, metadata_empty: bool, task_acceptance_present: bool, all_text: bool, result: bool) -> bool {
    let privileged = !appends || !metadata_empty || task_acceptance_present || !all_text;
    !result == privileged
}


pub open spec fn grant_expiry_result(now: u64, expiry: Option<u64>, result: ExpiryGate) -> bool {
    &&& (result is Unreadable) == (expiry is None)
    &&& match expiry {
        None => true,
        Some(expiry) => {
            &&& (result is NotFuture) == (expiry <= now)
            &&& (result is TooFar) == (expiry as int > now as int + 2592000)
            &&& (result is Valid) == (now < expiry && expiry as int <= now as int + 2592000)
        }
    }
}

pub open spec fn grant_disabled_result(recorded: Option<i64>, observed: Option<i64>, result: bool) -> bool {
    &&& (observed is None) ==> !result
    &&& (observed is Some) ==> result == (recorded != observed)
}

}

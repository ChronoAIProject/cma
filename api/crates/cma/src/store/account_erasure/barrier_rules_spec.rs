verus! {

pub open spec fn erasure_fence_plan_rule(cohort: Seq<&str>, result: ErasureFencePlan<'_>) -> bool {
    &&& result.collections@ =~= seq![
        "agent_profiles", "workspace_profiles", "sandbox_profiles",
        "trigger_definitions", "trigger_definition_revisions",
    ]
    &&& result.owner_field@ == "owner"@
    &&& result.owner_expression@ == "$owner"@
    &&& result.owner_type@ == "string"@
    &&& result.collation@ == "simple"@
    &&& result.cohort@ =~= cohort
}

pub open spec fn drain_start_rule(complete: bool, has_deadline: bool, result: DrainStart) -> bool {
    match result {
        DrainStart::Complete => complete,
        DrainStart::Install => !complete && !has_deadline,
        DrainStart::Observe => !complete && has_deadline,
    }
}

pub open spec fn drain_deadline_rule(now: i64, seconds: u64, result: Option<i64>) -> bool {
    let millis = seconds as int * 1000;
    if millis > i64::MAX || now + millis > i64::MAX {
        result.is_none()
    } else {
        result == Some((now + millis) as i64)
    }
}

pub open spec fn drain_observation_rule(deadline: Option<i64>, now: i64, result: Option<i64>) -> bool {
    match deadline {
        Some(until) if now < until => result.is_none(),
        _ => result == Some(now),
    }
}

pub open spec fn drain_reinstall_rule(observed: i64, modified: u64, result: Option<i64>) -> bool {
    match result {
        Some(at) => modified == 0 && at == observed,
        None => modified > 0,
    }
}

}

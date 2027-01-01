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

pub open spec fn drain_optional_text_equal(left: Option<&str>, right: Option<&str>) -> bool {
    match (left, right) {
        (None, None) => true,
        (Some(left), Some(right)) => left@ == right@,
        _ => false,
    }
}

pub open spec fn drain_optional_evidence_matches_rule(left: Option<&str>, right: Option<&str>, same: bool) -> bool {
    same <==> drain_optional_text_equal(left, right)
}

pub open spec fn drain_window_matches_rule(saved: &DrainWindow, current: &DrainWindow, same: bool) -> bool {
    same <==> saved.bound == current.bound && match (saved.record, current.record) {
        (None, None) => true,
        (Some(saved), Some(current)) =>
            saved.cohort@ == current.cohort@ && saved.evidence@ == current.evidence@
            && saved.lifetime == current.lifetime && saved.finality == current.finality
            && drain_optional_text_equal(saved.execution, current.execution)
            && drain_optional_text_equal(saved.sandbox, current.sandbox),
        _ => false,
    }
}

pub open spec fn completed_drain_receipt_rule(
    complete: bool, started: Option<i64>, seconds: Option<u64>, reached: Option<i64>, receipt: Option<DrainReceipt>,
) -> bool {
    let millis = seconds->Some_0 as int * 1000;
    let deadline = started->Some_0 as int + millis;
    let usable = complete && started.is_some() && seconds.is_some() && reached.is_some()
        && millis <= i64::MAX && deadline <= i64::MAX;
    match receipt {
        None => !usable,
        Some(receipt) => usable && receipt.started_at_ms == started->Some_0 && receipt.deadline_at_ms == deadline
            && receipt.reached_at_ms == reached->Some_0 && receipt.qualified_ms == millis,
    }
}

}

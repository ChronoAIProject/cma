verus! {

pub open spec fn lane_step_label_rule(step: &LaneStep, label: &str) -> bool {
    &&& ((step is Current) <==> label@ == "current"@)
    &&& ((step is Unconfigured) <==> label@ == "unconfigured"@)
    &&& ((step is Staged) <==> label@ == "staged"@)
    &&& ((step is Waiting) <==> label@ == "waiting"@)
    &&& ((step is Promoted) <==> label@ == "promoted"@)
    &&& ((step is Aborted) <==> label@ == "aborted"@)
    &&& ((step is Retargeted) <==> label@ == "retargeted"@)
    &&& ((step is Retiring) <==> label@ == "retiring"@)
    &&& ((step is Lost) <==> label@ == "lost"@)
}

pub open spec fn lane_candidate_deadline_rule<E>(
    retained: Option<i64>, step: &Result<LaneStep, E>, now_ms: i64, result: Option<i64>,
) -> bool {
    let cleared = step matches Ok(outcome) && (outcome is Promoted || outcome is Aborted);
    let staged = step matches Ok(outcome) && outcome is Staged;
    let new_deadline = now_ms as int + CANDIDATE_PREWARM_DEADLINE_MS as int;
    &&& (cleared ==> result.is_none())
    &&& (staged ==> result == Some(if new_deadline > i64::MAX { i64::MAX } else { new_deadline as i64 }))
    &&& (!cleared && !staged ==> result == retained)
}

pub open spec fn lane_sleep_rule(now_ms: i64, deadline_ms: Option<i64>, result: u64) -> bool {
    let gap = deadline_ms.unwrap() as int - now_ms as int;
    &&& 50 <= result <= 30_000
    &&& (deadline_ms.is_none() ==> result == 30_000)
    &&& (deadline_ms.is_some() && gap < 50 ==> result == 50)
    &&& (deadline_ms.is_some() && gap > 30_000 ==> result == 30_000)
    &&& (deadline_ms.is_some() && 50 <= gap <= 30_000
        ==> result == gap)
}

}

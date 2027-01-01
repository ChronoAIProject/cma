verus! {

pub open spec fn context_goal_update_kind_rule(observed: Option<&str>, result: bool) -> bool {
    result == (observed is Some && observed->0@ == "session_info_update"@)
}

pub open spec fn context_goal_same_session(observed: ContextGoalState<'_>, session: &str) -> bool {
    observed.session is Some && observed.session->0@ == session@
}

pub open spec fn context_goal_safe_rule(
    observed: ContextGoalState<'_>, session: &str, result: bool,
) -> bool {
    result == (observed.safe && context_goal_same_session(observed, session))
}

pub open spec fn context_goal_update_rule(
    retained: Option<ContextGoalState<'_>>, session: &str, absent: bool, result: Option<bool>,
) -> bool {
    let first = retained is None;
    let current = retained is Some && context_goal_same_session(retained->0, session);
    &&& (result is None) == (!first && !current)
    &&& (result == Some(true)) == (absent && (first || current && retained->0.safe))
    &&& (result == Some(false)) == ((first || current) && (!absent || current && !retained->0.safe))
}

pub open spec fn context_readiness_rule(
    observed: Option<bool>, transport: bool, result: ContextReadiness,
) -> bool {
    &&& (result is Confirmed) == (observed == Some(true))
    &&& (result is InspectTransport) == (observed is None && transport)
    &&& (result is Refuse) == (observed == Some(false) || observed is None && !transport)
}

pub open spec fn context_pending_prompt_rule(rows: Seq<bool>, found: bool) -> bool {
    found <==> exists |i: int| 0 <= i < rows.len() && rows[i]
}

pub open spec fn context_busy_observations_rule(waiters: usize, orphaned: Option<bool>, blocked: Option<bool>,
    pending: Option<bool>, busy: bool) -> bool {
    busy <==> waiters != 0 || orphaned == Some(true) || blocked == Some(true) || pending == Some(true)
}

pub open spec fn context_receipt_gate_rule(sequence: u64, busy: Option<bool>, allowed: bool) -> bool {
    allowed <==> sequence > 0 && busy == Some(false)
}

pub open spec fn context_local_ready_rule(busy: bool, safe: Option<bool>, allowed: bool) -> bool {
    allowed <==> !busy && safe == Some(true)
}

pub open spec fn context_refresh_admitted_rule(busy: bool, safe: Option<bool>, allowed: bool) -> bool {
    allowed <==> !busy && safe != Some(false)
}

}

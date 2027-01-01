verus! {

pub open spec fn due_turn_page_rule(
    floor: bool,
    cutoff_ms: i64,
    after: Option<(i64, &str)>,
    plan: Option<DuePage<'_>>,
) -> bool {
    match plan {
        None => !floor,
        Some(page) => floor
            && page.cutoff_ms == cutoff_ms
            && page.after == after
            && page.state_field@ == "record.conversation.turn_timeout.disposition.state"@
            && page.deadline_field@ == "record.conversation.turn_timeout.deadline_at_ms"@
            && page.id_field@ == "_id"@
            && page.state@ == "armed"@ && page.index@ == "agents_turn_policy_due"@
            && page.due_operator@ == "$lte"@
            && page.continuation_operator@ == "$gt"@
            && page.alternatives_operator@ == "$or"@
            && page.rows == 32 && page.query_seconds == 1,
    }
}

pub open spec fn due_turn_candidate_rule(
    id: Option<&str>,
    deadline_ms: Option<i64>,
    result: Option<(&str, i64)>,
) -> bool {
    match result {
        None => id is None || deadline_ms is None,
        Some((agent, deadline)) => id == Some(agent) && deadline_ms == Some(deadline),
    }
}

} // verus!

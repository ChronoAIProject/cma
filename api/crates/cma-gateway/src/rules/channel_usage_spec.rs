verus! {

pub open spec fn channel_usage_revision_rule(revision: u64, result: Option<i64>) -> bool {
    match result {
        Some(value) => 1 <= revision <= i64::MAX as u64 && value as int == revision as int,
        None => revision == 0 || revision > i64::MAX as u64,
    }
}

pub open spec fn channel_usage_pair_rule<S, E>(
    state: Option<S>, latest: Option<E>, result: Result<Option<(S, E)>, &'static str>,
) -> bool {
    match result {
        Ok(Some((value, event))) => state == Some(value) && latest == Some(event),
        Ok(None) => state is None && latest is None,
        Err(reason) => ((state is None) != (latest is None))
            && reason@ == "channel usage document or index is inconsistent"@,
    }
}

pub open spec fn channel_usage_index_rule(
    schema: Option<i64>, expected_schema: i64, revision: Option<i64>, expected_revision: i64,
    active: Option<bool>, expected_active: Option<bool>, result: bool,
) -> bool {
    result <==> (schema == Some(expected_schema)
        && revision == Some(expected_revision) && active == expected_active)
}

pub open spec fn channel_usage_binding_index_rule(
    observed: Option<Option<&str>>, expected: Option<&str>, result: bool,
) -> bool {
    result <==> match expected {
        None => observed is None,
        Some(id) => match observed {
            Some(Some(value)) => value@ == id@,
            _ => false,
        },
    }
}

pub open spec fn channel_usage_window_rule(
    cursor: i64, limit: u16, result: (Option<i64>, i64),
) -> bool {
    ((result.0 is None) <==> (cursor == 0))
        && ((result.0 is Some) ==> result.0 == Some(cursor))
        && result.1 as int - limit as int == 1
}

pub open spec fn channel_usage_event_index_rule(
    id: &str, agent: &str, schema: i64, revision: u64,
    binding: EventBinding, result: Option<EventIndex>,
) -> bool {
    match result {
        None => revision > i64::MAX as u64,
        Some(index) => index.id@ == id@ && index.agent@ == agent@ && index.schema == schema
            && index.revision as int == revision as int
            && match index.introduced_binding {
                Some(id) => (binding matches EventBinding::Attach(added) && id@ == added@)
                    || (binding matches EventBinding::Replace(replacement) && id@ == replacement@),
                None => binding is Use || binding is Detach,
            },
    }
}

pub open spec fn channel_usage_state_index_rule(
    agent: &str, schema: i64, revision: u64, active: bool, result: Option<StateIndex>,
) -> bool {
    match result {
        None => revision == 0 || revision > i64::MAX as u64,
        Some(index) => index.agent@ == agent@ && index.schema == schema && index.active == active
            && index.revision > 0 && index.revision as int == revision as int,
    }
}

pub open spec fn channel_usage_read_plan_rule(
    agent: &str, snapshot: bool, result: RetainedUsageRead,
) -> bool {
    result.agent@ == agent@ && result.newest_first == -1 && result.snapshot == snapshot
}

pub open spec fn channel_usage_history_query_rule(
    agent: &str, cursor: u64, limit: u16, result: Option<HistoryQuery>,
) -> bool {
    match result {
        None => cursor > i64::MAX as u64,
        Some(query) => query.agent@ == agent@ && query.after as int == cursor as int
            && query.limit as int - limit as int == 1 && query.oldest_first == 1
            && match query.predecessor {
                None => cursor == 0,
                Some(revision) => cursor > 0 && revision as int == cursor as int,
            },
    }
}

pub open spec fn channel_commit_read_rule(operation: &str, result: ChannelCommitRead<'_>) -> bool {
    result.key@ == "_id"@ && result.operation@ == operation@
}

pub open spec fn retained_revision_covers_commit_rule(retained: u64, committed: u64, result: bool) -> bool {
    result == (committed <= retained)
}

}

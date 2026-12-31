verus! {

pub open spec fn unique_index_rule(verified: bool, result: Result<(), &'static str>) -> bool {
    match result {
        Ok(()) => verified,
        Err(reason) => !verified && reason@ == "binding uniqueness is unverified; prepare schema and restart"@,
    }
}

pub open spec fn fresh_session_rule(has_time: bool, result: Result<(), &'static str>) -> bool {
    match result {
        Ok(()) => !has_time,
        Err(reason) => has_time && reason@ == "worker key read barrier is unavailable"@,
    }
}

pub open spec fn key_read_rule(current: bool, has_time: bool, result: KeyRead) -> bool {
    match result {
        KeyRead::Known => current,
        KeyRead::History => !current && has_time,
        KeyRead::Refuse(reason) => !current && !has_time
            && reason@ == "worker key read barrier is unavailable"@,
    }
}

pub open spec fn history_barrier_rule(has_time: bool, result: Result<(), &'static str>) -> bool {
    match result {
        Ok(()) => has_time,
        Err(reason) => !has_time && reason@ == "worker key read barrier is unavailable"@,
    }
}

pub open spec fn binding_conflict_rule(duplicate: bool, transient: bool, result: bool) -> bool {
    !result == (!duplicate && !transient)
}

pub open spec fn binding_key_presence_rule(hash: &str, query: BindingKeyPresence) -> bool {
    query.or@ == "$or"@ && query.current.0@ == "record.key_sha256"@
        && query.history.0@ == "key_history"@ && query.current.1@ == hash@
        && query.history.1@ == hash@
}

pub open spec fn live_binding_key_rule(hash: &str, query: LiveBindingKey) -> bool {
    query.current.0@ == "record.key_sha256"@ && query.current.1@ == hash@
        && query.state.0@ == "record.state.status"@ && query.state.1@ == "$ne"@
        && query.state.2@ == "retired"@
}

pub open spec fn binding_key_barrier_query_rule(
    read: BindingKeyRead, hash: &str, query: BindingKeyBarrierQuery,
) -> bool {
    query.read == read
        && (read is Current && query.key.0@ == "record.key_sha256"@
            || read is History && query.key.0@ == "key_history"@)
        && query.key.1@ == hash@ && query.projection.0@ == "_id"@ && query.projection.1 == 1
        && query.max_time_ms == 750
}

pub open spec fn binding_key_deadline_rule(timeout: (u64, &str)) -> bool {
    timeout.0 == 900 && timeout.1@ == "worker key classification deadline exceeded"@
}

}

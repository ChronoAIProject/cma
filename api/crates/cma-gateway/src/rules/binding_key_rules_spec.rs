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

}

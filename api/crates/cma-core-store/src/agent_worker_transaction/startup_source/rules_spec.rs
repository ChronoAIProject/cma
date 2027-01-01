verus! {

pub open spec fn ready_start_rule(stop_asked: bool, live: bool, continues: bool) -> bool {
    continues <==> live && !stop_asked
}

pub open spec fn ready_claim_rule(operation: bool, receiver: bool, held: bool) -> bool {
    held <==> operation && receiver
}

pub open spec fn ready_record_rule(same: bool, titled: bool, accepted: bool) -> bool {
    accepted <==> same || titled
}

pub open spec fn ready_waiting_rule(same: bool, admitted: bool, pending: bool, hold: bool, waits: bool) -> bool {
    waits <==> same && hold && (admitted ==> pending)
}

pub open spec fn startup_live_row_rule(row: &LiveStartup<'_>, id: &str, revision: i64, now: Option<i64>, live: bool) -> bool {
    live <==> {
        &&& row.id matches Some(stored) && stored@ == id@
        &&& row.revision == Some(revision)
        &&& row.status matches Some(status) && status@ == "starting"@
        &&& !row.cleanup && !row.history_sealed
        &&& now matches Some(clock)
        &&& row.lease_until matches Some(until) && clock < until
        &&& row.deadline matches Some(deadline) && clock < deadline
    }
}

}

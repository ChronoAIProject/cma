use cma_gateway::binding_key_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_unique_index(verified: bool) {
    let actual = unique_index(verified);
    let refused = unique_index(false);
    let ghost exact = match refused {
        Err(reason) => reason@ == "binding uniqueness is unverified; prepare schema and restart"@,
        _ => false,
    };
    assert((actual is Ok) == verified && exact); // checks unique_index_rule with binding_key_cases::check_unique_index in binding_documents::binding_key_barriers_require_exact_evidence
}

pub fn check_fresh_session(has_time: bool) {
    let actual = fresh_session(has_time);
    let refused = fresh_session(true);
    let ghost exact = match refused {
        Err(reason) => reason@ == "worker key read barrier is unavailable"@,
        _ => false,
    };
    assert((actual is Ok) == !has_time && exact); // checks fresh_session_rule with binding_key_cases::check_fresh_session in binding_documents::binding_key_barriers_require_exact_evidence
}

pub fn check_key_read(current: bool, has_time: bool) {
    let actual = key_read_outcome(current, has_time);
    let known = key_read_outcome(true, false);
    let history = key_read_outcome(false, true);
    let refused = key_read_outcome(false, false);
    let ghost exact = match refused {
        KeyRead::Refuse(reason) => reason@ == "worker key read barrier is unavailable"@,
        _ => false,
    };
    let ghost meaning = (actual is Known) == current && (actual is History) == (!current && has_time);
    assert(meaning && (known is Known) && (history is History) && exact); // checks key_read_rule with binding_key_cases::check_key_read in binding_documents::binding_key_barriers_require_exact_evidence
}

pub fn check_history_barrier(has_time: bool) {
    let actual = history_barrier(has_time);
    let refused = history_barrier(false);
    let ghost exact = match refused {
        Err(reason) => reason@ == "worker key read barrier is unavailable"@,
        _ => false,
    };
    assert((actual is Ok) == has_time && exact); // checks history_barrier_rule with binding_key_cases::check_history_barrier in binding_documents::binding_key_barriers_require_exact_evidence
}

pub fn check_binding_conflict(duplicate: bool, transient: bool) {
    let actual = binding_conflict(duplicate, transient);
    let ordinary = binding_conflict(false, false);
    let duplicate_only = binding_conflict(true, false);
    let transient_only = binding_conflict(false, true);
    assert(actual == (duplicate || transient) && !ordinary && duplicate_only && transient_only); // checks binding_conflict_rule with binding_key_cases::check_binding_conflict in binding_documents::binding_key_barriers_require_exact_evidence
}

pub fn check_binding_key_presence(hash: &str) {
    let query = binding_key_presence(hash);
    assert( // checks binding_key_presence_rule with binding_key_cases::check_binding_key_presence in binding_documents::binding_key_barriers_require_exact_evidence
        query.or@ == "$or"@ && query.current.0@ == "record.key_sha256"@
            && query.history.0@ == "key_history"@ && query.current.1@ == hash@
            && query.history.1@ == hash@
    );
}

pub fn check_live_binding_key(hash: &str) {
    let query = live_binding_key(hash);
    assert( // checks live_binding_key_rule with binding_key_cases::check_live_binding_key in binding_documents::binding_key_barriers_require_exact_evidence
        query.current.0@ == "record.key_sha256"@ && query.current.1@ == hash@
            && query.state.0@ == "record.state.status"@ && query.state.1@ == "$ne"@
            && query.state.2@ == "retired"@
    );
}

pub fn check_binding_key_barrier_query(hash: &str) {
    let barrier = binding_key_barrier_query(BindingKeyRead::Current, hash);
    let history = binding_key_barrier_query(BindingKeyRead::History, hash);
    assert( // checks binding_key_barrier_query_rule with binding_key_cases::check_binding_key_barrier_query in binding_documents::binding_key_barriers_require_exact_evidence
        barrier.read is Current && history.read is History
            && barrier.key.0@ == "record.key_sha256"@ && history.key.0@ == "key_history"@
            && barrier.key.1@ == hash@ && history.key.1@ == hash@
            && barrier.projection.0@ == "_id"@ && history.projection.0@ == "_id"@
            && barrier.projection.1 == 1 && history.projection.1 == 1
            && barrier.max_time_ms == 750 && history.max_time_ms == 750
    );
}

pub fn check_binding_key_deadline() {
    let timeout = binding_key_deadline();
    assert( // checks binding_key_deadline_rule with binding_key_cases::check_binding_key_deadline in binding_documents::binding_key_barriers_require_exact_evidence
        timeout.0 == 900 && timeout.1@ == "worker key classification deadline exceeded"@
    );
}

}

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

}

//! Select the worker key read outcome from verified index and causal barrier evidence.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("binding_key_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum KeyRead {
    Known,
    History,
    Refuse(&'static str),
}

// Rule — Only a verified unique index may authorize a live key or classification read.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures unique_index_rule(verified, result)))]
pub fn unique_index(verified: bool) -> Result<(), &'static str> {
    if verified {
        Ok(())
    } else {
        Err("binding uniqueness is unverified; prepare schema and restart")
    }
}

// Rule — Before a linearizable read the causal session must have no operation time.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures fresh_session_rule(has_time, result)))]
pub fn fresh_session(has_time: bool) -> Result<(), &'static str> {
    if has_time {
        Err("worker key read barrier is unavailable")
    } else {
        Ok(())
    }
}

// Rule — Current key presence wins; only a completed barrier authorizes history after a negative read.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures key_read_rule(current, has_time, result)))]
pub fn key_read_outcome(current: bool, has_time: bool) -> KeyRead {
    if current {
        KeyRead::Known
    } else if has_time {
        KeyRead::History
    } else {
        KeyRead::Refuse("worker key read barrier is unavailable")
    }
}

// Rule — History is authorized only by a session with a completed operation time.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures history_barrier_rule(has_time, result)))]
pub fn history_barrier(has_time: bool) -> Result<(), &'static str> {
    if has_time {
        Ok(())
    } else {
        Err("worker key read barrier is unavailable")
    }
}

// Rule — Only duplicate key or known transient MongoDB errors map to an optimistic conflict.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_conflict_rule(duplicate, transient, result)))]
pub fn binding_conflict(duplicate: bool, transient: bool) -> bool {
    duplicate || transient
}

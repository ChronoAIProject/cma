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

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct BindingKeyPresence<'a> {
    pub or: &'static str,
    pub current: (&'static str, &'a str),
    pub history: (&'static str, &'a str),
}

#[cfg_attr(verus_keep_ghost, verus_spec(query => ensures binding_key_presence_rule(hash, query)))]
pub fn binding_key_presence(hash: &str) -> BindingKeyPresence<'_> {
    BindingKeyPresence {
        or: "$or",
        current: ("record.key_sha256", hash),
        history: ("key_history", hash),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LiveBindingKey<'a> {
    pub current: (&'static str, &'a str),
    pub state: (&'static str, &'static str, &'static str),
}

#[cfg_attr(verus_keep_ghost, verus_spec(query => ensures live_binding_key_rule(hash, query)))]
pub fn live_binding_key(hash: &str) -> LiveBindingKey<'_> {
    LiveBindingKey {
        current: ("record.key_sha256", hash),
        state: ("record.state.status", "$ne", "retired"),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum BindingKeyRead {
    Current,
    History,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct BindingKeyBarrierQuery<'a> {
    pub key: (&'static str, &'a str),
    pub projection: (&'static str, i32),
    pub max_time_ms: u64,
    pub read: BindingKeyRead,
}

/// Use the unique current key for the barrier and the original key's history after it.
#[cfg_attr(verus_keep_ghost, verus_spec(query =>
    ensures binding_key_barrier_query_rule(read, hash, query),
))]
pub fn binding_key_barrier_query(read: BindingKeyRead, hash: &str) -> BindingKeyBarrierQuery<'_> {
    let field = match read {
        BindingKeyRead::Current => "record.key_sha256",
        BindingKeyRead::History => "key_history",
    };
    BindingKeyBarrierQuery {
        key: (field, hash),
        projection: ("_id", 1),
        max_time_ms: 750,
        read,
    }
}

/// Bound the complete classification, including both driver reads.
#[cfg_attr(verus_keep_ghost, verus_spec(timeout => ensures binding_key_deadline_rule(timeout)))]
pub fn binding_key_deadline() -> (u64, &'static str) {
    (900, "worker key classification deadline exceeded")
}

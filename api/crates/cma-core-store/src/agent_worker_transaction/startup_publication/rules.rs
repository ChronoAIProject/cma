//! Decide what a publication of a started Agent leaves behind.

use crate::agent_worker_transaction::startup_ready::rules::ReadyAnswer;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — A publication is asked for only with the proved open of its claim and a readable time.
#[cfg_attr(verus_keep_ghost, verus_spec(asked => ensures ready_asked_rule(proved, at, asked)))]
pub fn ready_asked(proved: bool, at: Option<u64>) -> bool {
    proved && at.is_some()
}

// Rule — Only a publication that released its lease is committed. One that was refused before its end never is.
#[cfg_attr(verus_keep_ghost, verus_spec(commits => ensures ready_commit_rule(ended, commits)))]
pub fn publication_committed(ended: Option<ReadyAnswer>) -> bool {
    matches!(ended, Some(ReadyAnswer::Committed))
}

// Rule — A receipt that was read answers for itself. An unreadable one has the given answer.
#[cfg_attr(verus_keep_ghost, verus_spec(answer => ensures ready_reread_rule(read, unresolved, answer)))]
pub fn reread_answer<T, E>(read: Result<T, E>, unresolved: T) -> T {
    match read {
        Ok(answer) => answer,
        Err(_) => unresolved,
    }
}

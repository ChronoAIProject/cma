#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("unknown_commit_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum UnknownCommitRead<T, R> {
    ReadAt(T),
    Observed(R),
    Unclear,
}

// Rule — A lost commit reply permits only a causally anchored read; only that read can supply a row.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures unknown_commit_read_rule(commit_time, read, next)))]
pub fn unknown_commit_read<T, R>(
    commit_time: Option<T>,
    read: Option<Option<R>>,
) -> UnknownCommitRead<T, R> {
    match (commit_time, read) {
        (Some(at), None) => UnknownCommitRead::ReadAt(at),
        (Some(_), Some(Some(row))) => UnknownCommitRead::Observed(row),
        _ => UnknownCommitRead::Unclear,
    }
}

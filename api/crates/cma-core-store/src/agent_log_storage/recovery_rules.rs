//! Admission and confirmation of an unchanged terminal Agent log head.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("recovery_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum FirstRead {
    Refuse,
    LookForSuccessor,
    ReadTail(u64),
}

/// A quarantine marker prevents all reads. An empty head needs only a successor probe.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures recovery_head_first_read(head, quarantined, plan)))]
pub fn first_read(head: u64, quarantined: bool) -> FirstRead {
    if quarantined {
        FirstRead::Refuse
    } else if head == 0 {
        FirstRead::LookForSuccessor
    } else {
        FirstRead::ReadTail(head)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Tail<'a> {
    pub agent: &'a str,
    pub sequence: u64,
    pub quarantined: bool,
}

/// Only original, nonquarantined tail evidence yields the exact signed successor bound.
#[cfg_attr(verus_keep_ghost, verus_spec(bound => ensures recovery_head_successor_bound(agent, head, tail, bound)))]
pub fn successor_bound(agent: &str, head: u64, tail: Tail<'_>) -> Option<i64> {
    if head == 0
        || head > i64::MAX as u64
        || tail.quarantined
        || tail.sequence != head
        || tail.agent != agent
    {
        return None;
    }
    Some(head as i64)
}

/// The successor lookup confirms the head only when it finds no row.
#[cfg_attr(verus_keep_ghost, verus_spec(confirmed => ensures recovery_head_confirmation(successor, confirmed)))]
pub fn confirms_head<R>(successor: Option<&R>) -> bool {
    successor.is_none()
}

/// Rule — A missing terminal log entry leaves recovery unconfirmed. Preserve a present entry's exact decode result.
#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures recovery_tail_read_result(&observed, &read)))]
pub fn recovery_tail_read<T, E>(observed: Option<Result<T, E>>) -> Result<Option<T>, E> {
    match observed {
        None => Ok(None),
        Some(Ok(entry)) => Ok(Some(entry)),
        Some(Err(error)) => Err(error),
    }
}

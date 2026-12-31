//! Held import identity and the logical-process projection of active receipts.
use crate::admission::JournalStatus;
use crate::mutation_subject::MutationSubject;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("indexed_process_spec.rs");

/// Scope zero observes the current config, historical scopes pin their exact generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures held_generation_rule(current, scope, result)))]
pub fn held_generation(current: u64, scope: u64) -> Option<u64> {
    if scope > current {
        None
    } else if scope == 0 {
        Some(current)
    } else {
        Some(scope)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum HeldKey<'a> {
    Resource(&'a str),
    Generation(u64),
}

/// Bind each decoded import to the exact resource key or journal generation supplied by its cursor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures held_key_rule(recorded, requested, result)))]
pub fn held_key(recorded: HeldKey<'_>, requested: HeldKey<'_>) -> bool {
    match (recorded, requested) {
        (HeldKey::Resource(a), HeldKey::Resource(b)) => a == b,
        (HeldKey::Generation(a), HeldKey::Generation(b)) => a == b,
        _ => false,
    }
}

/// The first retained row fixes the resource for the entire held import.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures authority_anchor_rule(present, first, last, result)))]
pub fn authority_anchor(present: Option<u64>, first: Option<u64>, last: Option<u64>) -> Option<(usize, u64)> {
    let a = present.unwrap_or(0);
    let b = first.unwrap_or(0);
    let c = last.unwrap_or(0);
    let maximum = a.max(b).max(c);
    match (present, first, last) {
        (Some(_), _, _) => Some((0, maximum)),
        (_, Some(_), _) => Some((1, maximum)),
        (_, _, Some(_)) => Some((2, maximum)),
        _ => None,
    }
}

/// The original present, earliest-deletion and last-deletion columns keep their places.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stored_columns_rule(actual, source, result)))]
pub fn stored_columns(actual: [Option<&[u8]>;3], source: [Option<&[u8]>;3]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= 3,
            forall|i: int| 0 <= i < index ==> same_payload_rule(#[trigger] actual@[i], source@[i], true),
        decreases 3 - index,
    ))]
    while index < 3 {
        match (actual[index], source[index]) {
            (None, None) => {}
            (Some(a), Some(b)) if crate::enforcement::exact_bytes(a,b) => {}
            _ => return false,
        }
        index += 1;
    }
    true
}

/// A started operation alone retains its pending charge.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retire_pending_rule(status, result)))]
pub fn retire_pending(status: JournalStatus) -> bool {
    !matches!(status, JournalStatus::Started)
}

/// Only Open and a completed Close can change a logical process.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures affected_process_rule(subject, status, result)))]
pub fn affected_process<'a>(subject: MutationSubject<'a>, status: JournalStatus) -> Option<&'a str> {
    match subject {
        MutationSubject::OpenAgent { agent, .. } => Some(agent),
        MutationSubject::CloseAgent { agent } if matches!(status,JournalStatus::Completed) => Some(agent),
        _ => None,
    }
}

/// Only an Open for the exact requested agent may supply working directory and home.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures opening_owner_rule(subject, requested, result)))]
pub fn opening_owner(subject: MutationSubject<'_>, requested: &str) -> bool {
    match subject {
        MutationSubject::OpenAgent { agent, .. } => agent == requested,
        _ => false,
    }
}

/// Refresh the existing coordinates only when SQLite ignored a duplicate insertion.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures refresh_process_rule(inserted, result)))]
pub fn refresh_process(inserted: usize) -> bool {
    inserted == 0
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum CounterAction {
    Debit,
    Credit(i64),
    Keep,
}

/// Mirror the signed row effect in the scoped process count.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures process_counter_rule(change, result)))]
pub fn process_counter(change: i64) -> CounterAction {
    if change < 0 {
        CounterAction::Debit
    } else if change > 0 {
        CounterAction::Credit(change)
    } else {
        CounterAction::Keep
    }
}

/// An expected live Open needs the exact retained operation. Return the live count contribution or refuse the import.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_open_rule(status, closed, operation, projected, result)))]
pub fn retained_open(status: JournalStatus, closed: bool, operation: &str, projected: Option<&str>) -> Option<bool> {
    if closed || matches!(status,JournalStatus::Failed) {
        return Some(false);
    }
    match projected {
        Some(id) if id == operation => Some(true),
        _ => None,
    }
}

/// Only the single SQLite integrity success token permits the accounting audit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures integrity_reply_rule(reply, result)))]
pub fn integrity_reply(reply: &str) -> bool {
    reply == "ok"
}

/// Process counts must be representable by the signed SQLite counter type.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures process_count_rule(count, result)))]
pub fn process_count(count: u64) -> Option<i64> {
    if count > i64::MAX as u64 { None } else { Some(count as i64) }
}

/// Missing index rows and missing projections must agree, otherwise both paths must be identical.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures process_coordinates_rule(actual, projected, result)))]
pub fn process_coordinates(actual: Option<(&str,&str)>, projected: Option<(&str,&str)>) -> bool {
    match (actual,projected) {
        (None,None) => true,
        (Some((cwd,home)),Some((dir,root))) => cwd == dir && home == root,
        _ => false,
    }
}

/// The database stays sealed for the exact configured generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sealed_generation_rule(admission, stored, expected, result)))]
pub fn sealed_generation(admission: &str, stored: &[u8], expected: u64) -> bool {
    admission == "import_held" && crate::enforcement::decode_fence(stored) == Some(expected)
}

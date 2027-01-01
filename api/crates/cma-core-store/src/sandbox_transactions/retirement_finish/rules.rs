//! Decide the events, the parent guard and the event numbers of a retirement seal.

use cma_sandbox_domain::status::SandboxStatus;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The events of one seal in the order of their numbers.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct SealedEvents<E> {
    /// How many of them belong to closed children.
    pub children: usize,
    pub kinds: Vec<E>,
}

/// Rule — Every closed Agent comes first, then every removed Workspace, then the change of status. No event is lost, and a count that does not fit is refused.
#[cfg_attr(verus_keep_ghost, verus_spec(events => ensures sealed_events_rule(agents@, workspaces@, status, events)))]
pub fn sealed_events<E>(
    agents: Vec<E>,
    workspaces: Vec<E>,
    status: Option<E>,
) -> Option<SealedEvents<E>> {
    let children = match agents.len().checked_add(workspaces.len()) {
        Some(children) => children,
        None => return None,
    };
    let (mut kinds, mut workspaces) = (agents, workspaces);
    kinds.append(&mut workspaces);
    if let Some(status) = status {
        kinds.push(status);
    }
    Some(SealedEvents { children, kinds })
}

/// Rule — The seal records a change of status, unless the Sandbox was retiring already.
#[cfg_attr(verus_keep_ghost, verus_spec(change => ensures seal_status_change_rule(previous, change)))]
pub fn seal_status_change(previous: SandboxStatus) -> Option<(SandboxStatus, SandboxStatus)> {
    match previous {
        SandboxStatus::Retiring => None,
        _ => Some((previous, SandboxStatus::Retiring)),
    }
}

/// How the parent takes its seal.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum SealPath<D> {
    /// The parent write still waits. The seal joins it in one update and one batch.
    WithParent(D),
    /// The parent is retiring in this transaction already. The seal follows its children.
    AfterChildren,
}

/// Rule — A parent write that still waits takes the seal with it. Without one the seal is written after the children.
#[cfg_attr(verus_keep_ghost, verus_spec(path => ensures seal_path_rule(waiting, path)))]
pub fn seal_path<D>(waiting: Option<D>) -> SealPath<D> {
    match waiting {
        Some(parent) => SealPath::WithParent(parent),
        None => SealPath::AfterChildren,
    }
}

/// The last event number that the parent may hold when it takes the seal.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LastEvent {
    Exactly(i64),
    Between { least: i64, most: i64 },
}

/// The parent row that may take the seal.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParentGuard {
    pub fence: Option<u64>,
    pub status: SandboxStatus,
    pub last_event: LastEvent,
}

/// Rule — The parent must still hold the fence, the status and the event number that the admission read. The first event takes the next number. A number that is negative or leaves no room for the events is refused.
#[cfg_attr(verus_keep_ghost, verus_spec(guard => ensures merged_parent_guard_rule(fence, status, last, events, guard)))]
pub fn merged_parent_guard(
    fence: Option<u64>,
    status: SandboxStatus,
    last: i64,
    events: i64,
) -> Option<(ParentGuard, u64)> {
    if last < 0 || events < 0 || last > i64::MAX - events {
        return None;
    }
    let guard = ParentGuard {
        fence,
        status,
        last_event: LastEvent::Exactly(last),
    };
    Some((guard, last as u64 + 1))
}

/// Rule — The parent must be retiring under the fence of the receipt, and its event number must leave room for the events.
#[cfg_attr(verus_keep_ghost, verus_spec(guard => ensures later_parent_guard_rule(fence, events, guard)))]
pub fn later_parent_guard(fence: u64, events: i64) -> Option<ParentGuard> {
    if events < 0 {
        return None;
    }
    Some(ParentGuard {
        fence: Some(fence),
        status: SandboxStatus::Retiring,
        last_event: LastEvent::Between {
            least: 0,
            most: i64::MAX - events,
        },
    })
}

/// Rule — The change of status has the last number that the update took, and the closed children have the numbers before it. No event has the number zero.
#[cfg_attr(verus_keep_ghost, verus_spec(first => ensures later_first_event_rule(last, children, first)))]
pub fn later_first_event(last: u64, children: u64) -> Option<u64> {
    match last.checked_sub(children) {
        Some(first) if first > 0 => Some(first),
        _ => None,
    }
}

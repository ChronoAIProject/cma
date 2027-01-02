//! Exact locked Workspace settlement and shared memory event sequence.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("create_workspace_memory_finish_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum MemoryEventSequenceError {
    MissingParent,
    Exhausted,
}

// Rule — A missing parent refuses before sequence calculation. Otherwise the next event is one after the exact existing count, including an absent event list, and an unrepresentable count or overflow refuses.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures memory_event_sequence_result(parent_present, count, result)))]
pub fn memory_event_sequence<E>(
    parent_present: bool,
    count: Option<Result<u64, E>>,
) -> Result<u64, MemoryEventSequenceError> {
    if !parent_present {
        return Err(MemoryEventSequenceError::MissingParent);
    }
    let count = match count {
        None => 0,
        Some(Ok(count)) => count,
        Some(Err(_)) => return Err(MemoryEventSequenceError::Exhausted),
    };
    match count.checked_add(1) {
        Some(next) => Ok(next),
        None => Err(MemoryEventSequenceError::Exhausted),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum MemoryTerminalObservation<W, V, E> {
    Transition {
        workspace: W,
        event: V,
        result: Result<(), E>,
    },
    Appended {
        workspace: W,
        result: Result<V, E>,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum MemoryTerminalAction<W, V, E> {
    Append { workspace: W, event: V },
    Install(W),
    Refuse(E),
}

// Rule — Only a successful local transition authorizes the exact event and candidate. Only its successful event append authorizes installing that candidate. Either failure retains its exact error.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures memory_terminal_write_result(observed, action)))]
pub fn memory_terminal_write<W, V, E>(
    observed: MemoryTerminalObservation<W, V, E>,
) -> MemoryTerminalAction<W, V, E> {
    match observed {
        MemoryTerminalObservation::Transition {
            workspace,
            event,
            result: Ok(()),
        } => MemoryTerminalAction::Append { workspace, event },
        MemoryTerminalObservation::Appended {
            workspace,
            result: Ok(_),
        } => MemoryTerminalAction::Install(workspace),
        MemoryTerminalObservation::Transition {
            result: Err(error), ..
        }
        | MemoryTerminalObservation::Appended {
            result: Err(error), ..
        } => MemoryTerminalAction::Refuse(error),
    }
}

// Rule — Preserve the distinct store error for a missing event parent or exhausted sequence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures memory_event_sequence_error_result(error, not_found, sequence_conflict, result)))]
pub fn memory_event_sequence_error<E>(
    error: MemoryEventSequenceError,
    not_found: E,
    sequence_conflict: E,
) -> E {
    match error {
        MemoryEventSequenceError::MissingParent => not_found,
        MemoryEventSequenceError::Exhausted => sequence_conflict,
    }
}

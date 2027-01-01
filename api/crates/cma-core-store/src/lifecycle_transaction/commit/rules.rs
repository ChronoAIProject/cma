//! Decide how the commit of one lifecycle phase is repeated, fenced and guarded.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The attempts of one commit that are already spent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Attempts {
    pub contended: usize,
    pub refreshed: usize,
}

/// Why a transaction without an effect ended.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AttemptCause {
    Contention,
    /// An Agent owner must be admitted first.
    Members,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AttemptNext {
    Run {
        spent: Attempts,
        delay_ms: Option<u64>,
    },
    Stop,
}

/// Rule — A transaction without an effect runs again within the limit. After contention it waits 10, 20, 40 and then always 80 ms. For new owners it starts at once, and they do not spend an attempt of the contention.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures next_attempt_rule(spent, limit, cause, next)))]
pub fn next_attempt(spent: Attempts, limit: usize, cause: AttemptCause) -> AttemptNext {
    match cause {
        AttemptCause::Contention if limit > 0 && spent.contended < limit - 1 => AttemptNext::Run {
            spent: Attempts {
                contended: spent.contended + 1,
                refreshed: spent.refreshed,
            },
            delay_ms: Some(match spent.contended {
                0 => 10,
                1 => 20,
                2 => 40,
                _ => 80,
            }),
        },
        AttemptCause::Members if spent.refreshed < limit => AttemptNext::Run {
            spent: Attempts {
                contended: spent.contended,
                refreshed: spent.refreshed + 1,
            },
            delay_ms: None,
        },
        _ => AttemptNext::Stop,
    }
}

/// Rule — With a segmented Agent log a checkpoint is fenced inside the transaction scope, before any log is published. Without one it is fenced after the scope was released.
#[cfg_attr(verus_keep_ghost, verus_spec(after => ensures checkpoint_fence_order_rule(segmented, after)))]
pub fn checkpoint_fence_follows_scope<R>(segmented: Option<R>) -> bool {
    match segmented {
        Some(_) => false,
        None => true,
    }
}

/// Rule — An Agent that was published with its segments is complete. Every other changed Agent gets its logs and its row here.
#[cfg_attr(verus_keep_ghost, verus_spec(here => ensures unsegmented_change_rule(recorded, here)))]
pub fn change_is_written_here<R>(recorded: Option<R>) -> bool {
    match recorded {
        Some(_) => false,
        None => true,
    }
}

/// Rule — The published text is completed exactly when the change ends, starts or replaces the active turn.
#[cfg_attr(verus_keep_ghost, verus_spec(changes => ensures active_turn_change_rule(stored, next, changes)))]
pub fn active_turn_changes(stored: Option<u64>, next: Option<u64>) -> bool {
    match (stored, next) {
        (None, None) => false,
        (Some(stored), Some(next)) => stored != next,
        _ => true,
    }
}

/// What one event of a lifecycle change says about its operation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LifecycleEvent {
    /// The source of the operation has ended.
    RecoveryQuiesced,
    Other,
}

/// Rule — A change ends the source of an operation when at least one of its events says so, wherever it stands.
#[cfg_attr(verus_keep_ghost, verus_spec(ended =>
    requires
        forall|i: int| 0 <= i < events@.len() ==> named.requires((&#[trigger] events@[i],)),
        one_name(events, named),
    ensures source_ended_rule(events, named, ended)
))]
pub fn source_ended<E>(events: &[E], named: impl Fn(&E) -> LifecycleEvent) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= events@.len(),
            forall|i: int| 0 <= i < events@.len() ==> named.requires((&#[trigger] events@[i],)),
            one_name(events, named),
            forall|i: int| 0 <= i < index ==> named.ensures((&#[trigger] events@[i],), LifecycleEvent::Other),
        decreases events@.len() - index,
    ))]
    while index < events.len() {
        if matches!(named(&events[index]), LifecycleEvent::RecoveryQuiesced) {
            return true;
        }
        index += 1;
    }
    false
}

/// What the row of the Sandbox must still hold for this change.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LifecycleGuard {
    /// Refuse the change.
    Refuse,
    /// The revision and the operation that ends its source.
    Recovery,
    /// The revision and the unexpired claim of the worker.
    Claim,
    /// The revision alone.
    Revision,
}

/// Rule — A change ends the source of an operation exactly when it leaves the event for it. Any other change of an admitted runtime transition must hold the claim of its worker.
#[cfg_attr(verus_keep_ghost, verus_spec(guard =>
    requires
        forall|i: int| 0 <= i < events@.len() ==> named.requires((&#[trigger] events@[i],)),
        one_name(events, named),
    ensures lifecycle_guard_rule(events, named, operation, transition, guard)
))]
pub fn lifecycle_guard<E>(
    events: &[E],
    named: impl Fn(&E) -> LifecycleEvent,
    operation: bool,
    transition: bool,
) -> LifecycleGuard {
    match (source_ended(events, named), operation) {
        (true, true) => LifecycleGuard::Recovery,
        (false, false) if transition => LifecycleGuard::Claim,
        (false, false) => LifecycleGuard::Revision,
        _ => LifecycleGuard::Refuse,
    }
}

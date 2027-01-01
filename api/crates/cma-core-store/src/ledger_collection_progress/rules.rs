//! When a parent is held for its ledger, and which progress marker is written.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// `home` reads whether the home is released, or that there is none. A marked parent is held unread.
#[cfg_attr(verus_keep_ghost, verus_spec(held =>
    requires home.requires(()), !marked ==> single_home(home),
    ensures ledger_retention_rule(marked, home, held),
))]
pub fn retention_held<E, F: FnOnce() -> Result<Option<bool>, E>>(
    marked: bool,
    home: F,
) -> Result<bool, E> {
    if marked {
        return Ok(true);
    }
    match home() {
        Ok(Some(released)) => Ok(!released),
        Ok(None) => Ok(false),
        Err(error) => Err(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum StoredMarker<T> {
    Absent,
    Malformed,
    Decoded(T),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MarkerRefusal {
    Malformed,
    Invalid,
}

/// A stored marker is used only when it is valid. Only an absent one reads as none.
#[cfg_attr(verus_keep_ghost, verus_spec(read =>
    requires forall |value: &T| #[trigger] valid.requires((value,)),
        stored matches StoredMarker::Decoded(value) ==> single_verdict(valid, &value),
    ensures ledger_marker_rule(stored, valid, read),
))]
pub fn usable_marker<T, F: Fn(&T) -> bool>(
    stored: StoredMarker<T>,
    valid: F,
) -> Result<Option<T>, MarkerRefusal> {
    match stored {
        StoredMarker::Absent => Ok(None),
        StoredMarker::Malformed => Err(MarkerRefusal::Malformed),
        StoredMarker::Decoded(value) => {
            if valid(&value) {
                Ok(Some(value))
            } else {
                Err(MarkerRefusal::Invalid)
            }
        }
    }
}

/// What a first progress must have. The flags say which later fields are present.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ProgressStart {
    pub revision: u64,
    pub fence: u64,
    pub sweep: u64,
    pub pending: bool,
    pub page: bool,
    pub cursor: bool,
    pub acknowledged: bool,
    pub complete: bool,
}

/// A hold starts with a valid progress at the first revision, lease and sweep, before any page or group.
/// `valid` is the domain's own check. It and `fields` see the same progress.
#[cfg_attr(verus_keep_ghost, verus_spec(starts =>
    requires valid.requires((initial,)), fields.requires((initial,)),
        single_verdict(valid, initial), single_start(fields, initial),
    ensures ledger_progress_start_rule(initial, valid, fields, starts),
))]
pub fn starts_collection<T, V: Fn(&T) -> bool, P: Fn(&T) -> ProgressStart>(
    initial: &T,
    valid: V,
    fields: P,
) -> bool {
    if !valid(initial) {
        return false;
    }
    let start = fields(initial);
    start.revision == 1
        && start.fence == 1
        && start.sweep == 1
        && !start.pending
        && !start.page
        && !start.cursor
        && !start.acknowledged
        && !start.complete
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HoldStep {
    Write,
    Kept,
    Conflict,
}

/// A repeated request keeps its own marker and never replaces another one.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    requires forall |left: &'a T, right: &'a T| #[trigger] equal.requires((left, right)),
        current matches Some(current) ==> crate::rules::single_answer(equal, (current, initial)),
    ensures ledger_hold_rule(current, initial, equal, step),
))]
pub fn hold_step<'a, T, F: Fn(&'a T, &'a T) -> bool>(
    current: Option<&'a T>,
    initial: &'a T,
    equal: F,
) -> HoldStep {
    match current {
        None => HoldStep::Write,
        Some(current) => {
            if equal(current, initial) {
                HoldStep::Kept
            } else {
                HoldStep::Conflict
            }
        }
    }
}

/// An unchanged progress is not written again.
#[cfg_attr(verus_keep_ghost, verus_spec(changes =>
    requires forall |left: &'a T, right: &'a T| #[trigger] equal.requires((left, right)),
        crate::rules::single_answer(equal, (next, current)),
    ensures ledger_progress_change_rule(next, current, equal, changes),
))]
pub fn progress_changes<'a, T, F: Fn(&'a T, &'a T) -> bool>(
    next: &'a T,
    current: &'a T,
    equal: F,
) -> bool {
    !equal(next, current)
}

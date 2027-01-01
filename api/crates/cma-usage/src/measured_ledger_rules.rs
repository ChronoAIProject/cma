//! Admission and retained identity for measured ledger reads and writes.

use crate::measured_index_backfill_rules::{measured_index_backfill_epoch, IndexedBackfillCommit};
use crate::usage_outbox_rules::same_outbox_text;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("measured_ledger_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PeriodBounds {
    pub from_ms: u64,
    pub to_ms: u64,
    pub cutoff_ms: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures
    measured_ledger_period_bounds_rule(bounds, windows, exact, maximum, accepted)
))]
pub fn measured_ledger_period_bounds(
    bounds: &PeriodBounds,
    windows: usize,
    exact: Option<usize>,
    maximum: usize,
) -> bool {
    let matching_count = match exact {
        Some(selected) => selected == windows,
        None => true,
    };
    matching_count && windows != 0
        && windows <= maximum
        && bounds.from_ms < bounds.to_ms
        && bounds.to_ms <= bounds.cutoff_ms
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PeriodWindow<'a> {
    pub owner: &'a str,
    pub sandbox: &'a str,
    pub from_ms: u64,
    pub to_ms: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures
    measured_ledger_period_window_rule(expected_owner, expected_sandbox, cursor, end, window, next)
))]
pub fn measured_ledger_period_window(
    expected_owner: &str,
    expected_sandbox: &str,
    cursor: u64,
    end: u64,
    window: &PeriodWindow<'_>,
) -> Option<u64> {
    if !same_outbox_text(Some(expected_owner), Some(window.owner))
        || !same_outbox_text(Some(expected_sandbox), Some(window.sandbox))
        || window.from_ms != cursor
        || window.to_ms > end
    {
        None
    } else {
        Some(window.to_ms)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PeriodSelection<'a> {
    pub revision: u64,
    pub evidence_id: &'a str,
    pub digest: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures
    measured_ledger_period_selection_rule(observed, observed_cutoff, cutoff, exact, accepted)
))]
pub fn measured_ledger_period_selection(
    observed: &PeriodSelection<'_>,
    observed_cutoff: u64,
    cutoff: u64,
    exact: Option<&PeriodSelection<'_>>,
) -> bool {
    if observed_cutoff > cutoff {
        return false;
    }
    match exact {
        None => true,
        Some(wanted) => observed.revision == wanted.revision
            && same_outbox_text(Some(observed.evidence_id), Some(wanted.evidence_id))
            && same_outbox_text(Some(observed.digest), Some(wanted.digest)),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures
    measured_ledger_append_admission_rule(previous, requested, retained, maximum, allowed)
))]
pub fn measured_ledger_append_admission(
    previous: Option<u64>,
    requested: u64,
    retained: usize,
    maximum: usize,
) -> bool {
    retained < maximum && measured_index_backfill_epoch(previous) == Some(requested)
}

#[cfg_attr(verus_keep_ghost, verus_spec(held => ensures
    measured_ledger_interval_claim_rule(matched, inserted, held)
))]
pub fn measured_ledger_interval_claim(matched: u64, inserted: bool) -> bool {
    matched == 1 || inserted
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LedgerCommitAction {
    Return,
    Retry,
    ResolveRetained,
    Unavailable,
}

#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures
    measured_ledger_commit_action_rule(commit, action)
))]
pub fn measured_ledger_commit_action(commit: IndexedBackfillCommit) -> LedgerCommitAction {
    match commit {
        IndexedBackfillCommit::Committed => LedgerCommitAction::Return,
        IndexedBackfillCommit::Retry => LedgerCommitAction::Retry,
        IndexedBackfillCommit::Unknown => LedgerCommitAction::ResolveRetained,
        IndexedBackfillCommit::Failed => LedgerCommitAction::Unavailable,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct CorrectionKey<'a> {
    pub evidence_id: &'a str,
    pub digest: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures
    measured_ledger_correction_key_rule(requested, retained, matches)
))]
pub fn measured_ledger_correction_key(
    requested: Option<CorrectionKey<'_>>,
    retained: Option<CorrectionKey<'_>>,
) -> bool {
    match (requested, retained) {
        (Some(requested), Some(retained)) => {
            same_outbox_text(Some(requested.evidence_id), Some(retained.evidence_id))
                && same_outbox_text(Some(requested.digest), Some(retained.digest))
        }
        (None, None) => true,
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LedgerScope<'a> {
    pub owner: &'a str,
    pub sandbox: &'a str,
    pub window: &'a str,
    pub from_ms: u64,
    pub to_ms: u64,
    pub rate_card: &'a str,
    pub rate_card_version: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures
    measured_ledger_scope_rule(requested, retained, matches)
))]
pub fn measured_ledger_scope(requested: &LedgerScope<'_>, retained: &LedgerScope<'_>) -> bool {
    requested.from_ms == retained.from_ms
        && requested.to_ms == retained.to_ms
        && requested.rate_card_version == retained.rate_card_version
        && same_outbox_text(Some(requested.owner), Some(retained.owner))
        && same_outbox_text(Some(requested.sandbox), Some(retained.sandbox))
        && same_outbox_text(Some(requested.window), Some(retained.window))
        && same_outbox_text(Some(requested.rate_card), Some(retained.rate_card))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LedgerRequest<'a> {
    pub scope: LedgerScope<'a>,
    pub cutoff_ms: u64,
    pub correction: Option<CorrectionKey<'a>>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures
    measured_ledger_request_rule(requested, retained, matches)
))]
pub fn measured_ledger_request(
    requested: &LedgerRequest<'_>,
    retained: &LedgerRequest<'_>,
) -> bool {
    requested.cutoff_ms == retained.cutoff_ms
        && measured_ledger_scope(&requested.scope, &retained.scope)
        && measured_ledger_correction_key(requested.correction, retained.correction)
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures
    measured_ledger_history_row_rule(observed, expected, retained, maximum, accepted)
))]
pub fn measured_ledger_history_row(
    observed: Option<i64>,
    expected: i64,
    retained: usize,
    maximum: usize,
) -> bool {
    observed == Some(expected) && retained < maximum
}

#[cfg_attr(verus_keep_ghost, verus_spec(total => ensures
    measured_ledger_history_bytes_rule(retained, incoming, limit, total)
))]
pub fn measured_ledger_history_bytes(
    retained: usize,
    incoming: usize,
    limit: usize,
) -> Option<usize> {
    let total = retained.checked_add(incoming)?;
    if total <= limit { Some(total) } else { None }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LedgerSubject<'a> {
    pub owner: &'a str,
    pub sandbox: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures
    measured_ledger_lifecycle_identity_rule(expected, observed, expected_revision, observed_revision, matches)
))]
pub fn measured_ledger_lifecycle_identity(
    expected: &LedgerSubject<'_>,
    observed: &LedgerSubject<'_>,
    expected_revision: Option<u64>,
    observed_revision: u64,
) -> bool {
    let valid_revision = match expected_revision {
        Some(revision) => observed_revision == revision,
        None => observed_revision != 0,
    };
    valid_revision
        && same_outbox_text(Some(expected.owner), Some(observed.owner))
        && same_outbox_text(Some(expected.sandbox), Some(observed.sandbox))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LedgerPosition {
    pub seconds: u64,
    pub source_sequence: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures
    measured_ledger_lifecycle_tip_rule(state, event, matches)
))]
pub fn measured_ledger_lifecycle_tip(state: &LedgerPosition, event: &LedgerPosition) -> bool {
    state.seconds == event.seconds && state.source_sequence == event.source_sequence
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum LedgerBoundary {
    Before,
    At,
    After,
}

#[cfg_attr(verus_keep_ghost, verus_spec(position => ensures
    measured_ledger_event_time_rule(seconds, boundary_ms, position)
))]
pub fn measured_ledger_event_time(seconds: u64, boundary_ms: u64) -> Option<LedgerBoundary> {
    let millis = seconds.checked_mul(1000)?;
    Some(if millis < boundary_ms {
        LedgerBoundary::Before
    } else if millis == boundary_ms {
        LedgerBoundary::At
    } else {
        LedgerBoundary::After
    })
}

#[cfg_attr(verus_keep_ghost, verus_spec(covered => ensures
    measured_ledger_event_predecessor_rule(first, boundary_ms, covered)
))]
pub fn measured_ledger_event_predecessor(
    first: Option<(u64, u64)>,
    boundary_ms: u64,
) -> bool {
    match first {
        None => false,
        Some((revision, seconds)) => {
            revision <= 1 || matches!(
                measured_ledger_event_time(seconds, boundary_ms),
                Some(LedgerBoundary::Before | LedgerBoundary::At)
            )
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(clear => ensures
    measured_ledger_interval_clear_rule(legacy, indexed, clear)
))]
pub fn measured_ledger_interval_clear(legacy: bool, indexed: bool) -> bool {
    !legacy && !indexed
}

#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures
    measured_ledger_exact_coordinate_rule(observed, expected, same)
))]
pub fn measured_ledger_exact_coordinate(observed: u64, expected: u64) -> bool {
    observed == expected
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum LedgerEventSearch {
    LocatePredecessor,
    ReachEnd,
}

#[cfg_attr(verus_keep_ghost, verus_spec(reached => ensures
    measured_ledger_event_reaches_rule(seconds, boundary_ms, search, reached)
))]
pub fn measured_ledger_event_reaches(
    seconds: u64,
    boundary_ms: u64,
    search: LedgerEventSearch,
) -> Option<bool> {
    let position = measured_ledger_event_time(seconds, boundary_ms)?;
    Some(match search {
        LedgerEventSearch::LocatePredecessor =>
            matches!(position, LedgerBoundary::Before | LedgerBoundary::At),
        LedgerEventSearch::ReachEnd =>
            matches!(position, LedgerBoundary::At | LedgerBoundary::After),
    })
}

#[cfg_attr(verus_keep_ghost, verus_spec(middle => ensures
    measured_ledger_search_probe_rule(low, high, middle)
))]
pub fn measured_ledger_search_probe(low: u64, high: u64) -> Option<u64> {
    if low < high { Some(low + (high - low) / 2) } else { None }
}

#[cfg_attr(verus_keep_ghost, verus_spec(next =>
    requires low <= middle < high,
    ensures measured_ledger_search_next_rule(low, middle, high, seconds, start_ms, next)
))]
pub fn measured_ledger_search_next(
    low: u64,
    middle: u64,
    high: u64,
    seconds: u64,
    start_ms: u64,
) -> Option<(u64, u64)> {
    if measured_ledger_event_reaches(seconds, start_ms, LedgerEventSearch::LocatePredecessor)? {
        Some((middle + 1, high))
    } else {
        Some((low, middle))
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(start => ensures
    measured_ledger_scan_start_rule(low, start)
))]
pub fn measured_ledger_scan_start(low: u64) -> u64 {
    if low <= 2 { 1 } else { low - 1 }
}

#[cfg_attr(verus_keep_ghost, verus_spec(bounds => ensures
    measured_ledger_interval_bounds_rule(from_ms, to_ms, bounds)
))]
pub fn measured_ledger_interval_bounds(
    from_ms: u64,
    to_ms: u64,
) -> Option<(i64, i64, i64, i64)> {
    if from_ms > i64::MAX as u64 || to_ms > i64::MAX as u64 {
        return None;
    }
    let from = from_ms as i64;
    let to = to_ms as i64;
    Some((from, to, from / 1000, to / 1000))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetainedRevision<'a> {
    pub scope: LedgerScope<'a>,
    pub cutoff_ms: u64,
    pub revision: u64,
    pub key: CorrectionKey<'a>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures
    measured_ledger_successor_rule(prior, next, revision, accepted)
))]
pub fn measured_ledger_successor(
    prior: &RetainedRevision<'_>,
    next: &LedgerRequest<'_>,
    revision: u64,
) -> bool {
    measured_ledger_scope(&prior.scope, &next.scope)
        && measured_index_backfill_epoch(Some(prior.revision)) == Some(revision)
        && prior.cutoff_ms <= next.cutoff_ms
        && measured_ledger_correction_key(next.correction, Some(prior.key))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LedgerBodyFailure<E> {
    Store(E),
    Driver { confirmed_retry: bool },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LedgerBodyAction<E> {
    Refuse(E),
    Retry,
    ResolveRetained,
}

#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures
    measured_ledger_body_action_rule(failure, action)
))]
pub fn measured_ledger_body_action<E>(failure: LedgerBodyFailure<E>) -> LedgerBodyAction<E> {
    match failure {
        LedgerBodyFailure::Store(error) => LedgerBodyAction::Refuse(error),
        LedgerBodyFailure::Driver { confirmed_retry: true } => LedgerBodyAction::Retry,
        LedgerBodyFailure::Driver { confirmed_retry: false } => LedgerBodyAction::ResolveRetained,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LedgerBatchSchema {
    Fixed,
    Interval,
}

#[cfg_attr(verus_keep_ghost, verus_spec(schema => ensures
    measured_ledger_schema_rule(version, schema)
))]
pub fn measured_ledger_schema(version: Option<i64>) -> Option<LedgerBatchSchema> {
    match version {
        Some(1) => Some(LedgerBatchSchema::Fixed),
        Some(2) => Some(LedgerBatchSchema::Interval),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(seconds => ensures
    measured_ledger_window_seconds_rule(from_ms, to_ms, seconds)
))]
pub fn measured_ledger_window_seconds(from_ms: u64, to_ms: u64) -> (i64, i64) {
    ((from_ms / 1000) as i64, (to_ms / 1000) as i64)
}

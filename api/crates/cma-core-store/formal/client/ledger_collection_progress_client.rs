use cma_core_store::ledger_collection_progress::rules::*;
use vstd::prelude::*;

verus! {

fn same(left: &u8, right: &u8) -> (same: bool)
    ensures same == (*left == *right),
{
    *left == *right
}

fn positive(value: &u8) -> (positive: bool)
    ensures positive == (*value > 0),
{
    *value > 0
}

pub fn a_marked_parent_is_always_held() {
    let released = || -> (home: Result<Option<bool>, u8>) ensures home == Ok::<Option<bool>, u8>(Some(true)) { Ok(Some(true)) };
    let open = || -> (home: Result<Option<bool>, u8>) ensures home == Ok::<Option<bool>, u8>(Some(false)) { Ok(Some(false)) };
    let none = || -> (home: Result<Option<bool>, u8>) ensures home == Ok::<Option<bool>, u8>(None) { Ok(None) };
    let corrupt = || -> (home: Result<Option<bool>, u8>) ensures home == Err::<Option<bool>, u8>(3) { Err(3) };
    let marked = retention_held(true, corrupt);
    let settled = retention_held(false, released);
    let running = retention_held(false, open);
    let absent = retention_held(false, none);
    let refused = retention_held(false, corrupt);
    let ghost unmarked = settled == Ok::<bool, u8>(false) && running == Ok::<bool, u8>(true) && absent == Ok::<bool, u8>(false);
    assert(marked == Ok::<bool, u8>(true) && unmarked && refused is Err); // checks ledger_retention_rule with ledger_collection_progress_client::a_marked_parent_is_always_held in ledger_collection_progress::a_parent_is_held_by_its_marker_or_home
}

pub fn an_unusable_marker_is_never_absent() {
    let absent = usable_marker(StoredMarker::<u8>::Absent, positive);
    let malformed = usable_marker(StoredMarker::<u8>::Malformed, positive);
    let invalid = usable_marker(StoredMarker::Decoded(0u8), positive);
    let valid = usable_marker(StoredMarker::Decoded(4u8), positive);
    let ghost refused = malformed == Err::<Option<u8>, MarkerRefusal>(MarkerRefusal::Malformed)
        && invalid == Err::<Option<u8>, MarkerRefusal>(MarkerRefusal::Invalid);
    assert(refused && absent == Ok::<Option<u8>, MarkerRefusal>(None) && valid == Ok::<Option<u8>, MarkerRefusal>(Some(4u8))); // checks ledger_marker_rule with ledger_collection_progress_client::an_unusable_marker_is_never_absent in ledger_collection_progress::a_stored_marker_is_absent_malformed_or_decoded
}

pub struct Initial {
    pub bound: bool,
    pub start: ProgressStart,
}

fn bound(initial: &Initial) -> (bound: bool)
    ensures bound == initial.bound,
{
    initial.bound
}

fn start(initial: &Initial) -> (start: ProgressStart)
    ensures start == initial.start,
{
    initial.start
}

pub fn a_hold_starts_before_any_group() {
    let first = ProgressStart { revision: 1, fence: 1, sweep: 1, pending: false, page: false, cursor: false, acknowledged: false, complete: false };
    let begins = starts_collection(&Initial { bound: true, start: first }, bound, start);
    let unbound = starts_collection(&Initial { bound: false, start: first }, bound, start);
    let later = starts_collection(&Initial { bound: true, start: ProgressStart { fence: 2, ..first } }, bound, start);
    let selected = starts_collection(&Initial { bound: true, start: ProgressStart { pending: true, ..first } }, bound, start);
    let done = starts_collection(&Initial { bound: true, start: ProgressStart { complete: true, ..first } }, bound, start);
    assert(begins && !unbound && !later && !selected && !done); // checks ledger_progress_start_rule with ledger_collection_progress_client::a_hold_starts_before_any_group in ledger_collection_progress::a_hold_starts_with_a_first_progress
}

pub fn a_repeated_hold_never_replaces_another() {
    let new = hold_step(None, &4u8, same);
    let own = hold_step(Some(&4u8), &4, same);
    let other = hold_step(Some(&5u8), &4, same);
    assert(new is Write && own is Kept && other is Conflict); // checks ledger_hold_rule with ledger_collection_progress_client::a_repeated_hold_never_replaces_another in ledger_collection_progress::a_hold_starts_with_a_first_progress
}

pub fn an_unchanged_progress_is_not_written() {
    let moved = progress_changes(&5u8, &4, same);
    let still = progress_changes(&4u8, &4, same);
    assert(moved && !still); // checks ledger_progress_change_rule with ledger_collection_progress_client::an_unchanged_progress_is_not_written in ledger_collection_progress::a_hold_starts_with_a_first_progress
}

}

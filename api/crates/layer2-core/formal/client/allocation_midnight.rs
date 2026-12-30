#![feature(proc_macro_hygiene)]

#[path = "../../src/sandbox_metrics/allocation/midnight.rs"]
mod midnight;
#[path = "../../src/sandbox_usage/kind.rs"]
mod usage_event_kind;
mod sandbox_usage {
    pub use crate::usage_event_kind::UsageEventKind;
}
use midnight::{joins_at, start_event, tail_anchored, Continuity, EventScope, RevisionEdge, RevisionSpan};
use sandbox_usage::UsageEventKind;
use vstd::prelude::*;

verus! {

pub fn check_midnight_join(left: RevisionEdge, right: RevisionEdge) {
    let actual = joins_at(left, right, 100);
    let crossing = RevisionEdge { revision: 5, start: 40, end: 160 };
    let near = RevisionEdge { revision: 5, start: 41, end: 160 };
    let six = RevisionEdge { revision: 6, start: 100, end: 100 };
    let eight = RevisionEdge { revision: 8, start: 100, end: 160 };
    let one_interval = joins_at(crossing, crossing, 100);
    let different = joins_at(crossing, near, 100);
    let gap = joins_at(six, eight, 100);
    let adjacent = joins_at(crossing, six, 100);
    assert((left.revision as int + 1 == right.revision as int ==> actual) && one_interval && !different && !gap && adjacent); // checks midnight_join_rule as allocation_midnight_join with check_midnight_join in sandbox_metrics::allocation::tests::midnight_split_preserves_strict_outer_edges_gaps_and_a_spanning_revision
}

pub fn check_start_event(from: u64, to: u64, created: u64, left: u64, right: u64) {
    let actual = start_event(from, to, created, left, right);
    let at_start = start_event(100, 160, 40, 100, 100);
    let creation = start_event(100, 160, 100, 100, 100);
    let at_end = start_event(100, 160, 40, 160, 160);
    let spanning = start_event(100, 160, 40, 40, 160);
    assert((actual ==> left == from && right == from && created < from < to) && at_start && !creation && !at_end && !spanning); // checks start_event_rule as allocation_midnight_start with check_start_event in sandbox_metrics::allocation::tests::midnight_split_preserves_strict_outer_edges_gaps_and_a_spanning_revision
}

pub fn check_pushed_edge() {
    let five = RevisionEdge { revision: 5, start: 40, end: 100 };
    let seven = RevisionEdge { revision: 7, start: 100, end: 100 };
    let mut span = RevisionSpan { first: Some(five), last: Some(five), broken: false };
    span.push(seven);
    assert(span.first == Some(five) && span.last == Some(seven) && span.broken); // checks pushed_edge as allocation_midnight_push with check_pushed_edge in sandbox_metrics::allocation::tests::midnight_split_preserves_strict_outer_edges_gaps_and_a_spanning_revision
}

pub fn check_appended_span(span: RevisionSpan, next: RevisionSpan) {
    let mut actual = span;
    actual.append(next, Some(100));
    let five = RevisionEdge { revision: 5, start: 40, end: 100 };
    let six = RevisionEdge { revision: 6, start: 100, end: 100 };
    let eight = RevisionEdge { revision: 8, start: 100, end: 160 };
    let mut left = RevisionSpan { first: Some(five), last: Some(five), broken: false };
    let right = RevisionSpan { first: Some(six), last: Some(eight), broken: false };
    left.append(right, Some(100));
    assert((span.broken || next.broken ==> actual.broken) && left.first == Some(five) && left.last == Some(eight) && !left.broken); // checks appended_span as allocation_midnight_append with check_appended_span in sandbox_metrics::allocation::tests::midnight_split_preserves_strict_outer_edges_gaps_and_a_spanning_revision
}

pub fn check_joined_continuity() {
    let five = RevisionEdge { revision: 5, start: 40, end: 100 };
    let six = RevisionEdge { revision: 6, start: 100, end: 100 };
    let eight = RevisionEdge { revision: 8, start: 100, end: 160 };
    let one = RevisionSpan { first: Some(five), last: Some(five), broken: false };
    let eight_only = RevisionSpan { first: Some(eight), last: Some(eight), broken: false };
    let one_right = RevisionSpan { first: Some(six), last: Some(eight), broken: false };
    let left = Continuity { boundary: 40, from: 40, to: 100, observed: one, with_start: one, at_start: one, tail_revision: None };
    let right = Continuity { boundary: 100, from: 100, to: 160, observed: eight_only, with_start: one_right, at_start: one_right, tail_revision: None };
    let missing = Continuity { with_start: RevisionSpan { broken: true, ..one_right }, ..right };
    let wrong_cut = Continuity { boundary: 101, ..right };
    let mut complete = left;
    let mut incomplete = left;
    let mut misplaced = left;
    let joined = complete.join(right);
    let known_gap = incomplete.join(missing);
    let refused = misplaced.join(wrong_cut);
    assert(joined && complete.observed.last == Some(eight) && complete.to == 160 && !known_gap && incomplete.observed.broken && !refused && misplaced.to == 100); // checks joined_continuity as allocation_midnight_carry with check_joined_continuity in sandbox_metrics::allocation::tests::midnight_split_preserves_strict_outer_edges_gaps_and_a_spanning_revision
}

pub fn check_tail_anchor(observed: Option<RevisionEdge>, revision: u64) {
    let actual = tail_anchored(observed, revision);
    let five = RevisionEdge { revision: 5, start: 40, end: 100 };
    let empty = tail_anchored(None, 8);
    let matches = tail_anchored(Some(five), 5);
    let stale = tail_anchored(Some(five), 8);
    assert((observed is Some && actual ==> observed->0.revision == revision) && empty && matches && !stale); // checks tail_anchor_rule as allocation_midnight_tail with check_tail_anchor in sandbox_metrics::allocation::tests::midnight_split_cannot_use_an_empty_slice_to_bypass_the_tail_revision
}

pub fn check_prepend_boundary(before: Continuity) {
    let six = RevisionEdge { revision: 6, start: 100, end: 100 };
    let seven = RevisionEdge { revision: 7, start: 100, end: 100 };
    let eight = RevisionEdge { revision: 8, start: 100, end: 160 };
    let cached = RevisionSpan { first: Some(six), last: Some(six), broken: false };
    let appended = RevisionSpan { first: Some(seven), last: Some(seven), broken: false };
    let observed = RevisionSpan { first: Some(eight), last: Some(eight), broken: false };
    let prepared = Continuity { boundary: 100, from: 100, to: 160, observed, with_start: cached, at_start: cached, tail_revision: None };
    let mut actual = Continuity { at_start: appended, ..prepared };
    actual.prepend(prepared);
    let mut mismatched = Continuity { boundary: 101, ..prepared };
    mismatched.prepend(prepared);
    let mut other = before;
    other.prepend(prepared);
    assert(actual.at_start.first == Some(six) && actual.at_start.last == Some(seven) && actual.with_start.first == Some(six) && actual.with_start.last == Some(eight) && !actual.with_start.broken && mismatched.with_start == prepared.with_start && other.observed == before.observed); // checks prepended_evidence as allocation_midnight_prepend with check_prepend_boundary in sandbox_metrics::allocation::tests::midnight_split_preserves_strict_outer_edges_gaps_and_a_spanning_revision
}

} // verus!

verus! {

pub fn check_observed_edge() {
    let empty = RevisionSpan { first: None, last: None, broken: false };
    let initial = Continuity { boundary: 100, from: 100, to: 160,
        observed: empty, with_start: empty, at_start: empty, tail_revision: None };
    let first = RevisionEdge { revision: 7, start: 100, end: 160 };
    let at_cut = RevisionEdge { revision: 6, start: 100, end: 100 };
    let at_end = RevisionEdge { revision: 8, start: 160, end: 160 };
    let spanning = RevisionEdge { revision: 9, start: 90, end: 170 };
    proof {
        reveal_strlit("same-sandbox");
        reveal_strlit("owner");
        reveal_strlit("foreign");
    }
    let owner = EventScope { sandbox: "same-sandbox", owner: "owner" };
    let other = EventScope { sandbox: "same-sandbox", owner: "foreign" };
    let kind = UsageEventKind::Checkpoint;
    let mut strict = initial;
    let admitted = strict.observe(40, first, owner, owner, 100, kind);
    let mut foreign = initial;
    let boundary_only = foreign.observe(40, at_cut, owner, other, 100, kind);
    let mut outside = initial;
    outside.observe(40, at_end, owner, owner, 100, kind);
    let mut shared = initial;
    shared.observe(40, spanning, owner, owner, 100, kind);
    let mut overlap = initial;
    let refused = overlap.observe(40, first, owner, owner, 110, kind);
    let mut baseline = initial;
    let refused_baseline = baseline.observe(40, first, owner, owner, 100, UsageEventKind::Baseline);
    assert(admitted && strict.observed.first == Some(first) && strict.observed.last == Some(first) && boundary_only && foreign.at_start.broken && foreign.at_start.first is None && outside.observed.last is None && shared.observed.last == Some(spanning) && !refused && overlap.observed.last is None && !refused_baseline && baseline.observed.last is None); // checks observed_edge as allocation_midnight_observe with check_observed_edge in sandbox_metrics::allocation::tests::midnight_split_preserves_strict_outer_edges_gaps_and_a_spanning_revision
}

pub fn check_finalized_evidence() {
    let six = RevisionEdge { revision: 6, start: 100, end: 100 };
    let eight = RevisionEdge { revision: 8, start: 100, end: 160 };
    let at_start = RevisionSpan { first: Some(six), last: Some(six), broken: false };
    let observed = RevisionSpan { first: Some(eight), last: Some(eight), broken: false };
    let empty = RevisionSpan { first: None, last: None, broken: false };
    let mut split = Continuity { boundary: 100, from: 100, to: 160,
        observed, with_start: empty, at_start, tail_revision: None };
    split.finish();
    assert(split.with_start.first == Some(six) && split.with_start.last == Some(eight) && split.with_start.broken && split.observed == observed); // checks finalized_evidence as allocation_midnight_finish with check_finalized_evidence in sandbox_metrics::allocation::tests::midnight_split_preserves_strict_outer_edges_gaps_and_a_spanning_revision
}

} // verus!

verus! {

pub fn check_merged_slice() {
    let five = RevisionEdge { revision: 5, start: 40, end: 100 };
    let span = RevisionSpan { first: Some(five), last: Some(five), broken: false };
    let empty = RevisionSpan { first: None, last: None, broken: false };
    let left = Continuity { boundary: 40, from: 40, to: 100,
        observed: span, with_start: span, at_start: empty, tail_revision: None };
    let right = Continuity { boundary: 100, from: 100, to: 160,
        observed: empty, with_start: empty, at_start: empty, tail_revision: Some(5) };
    let mut exact = left;
    let admitted = exact.merge_slice(right, true, true);
    let mut incomplete = left;
    let unknown = incomplete.merge_slice(right, true, false);
    let mut outdated = left;
    let stale = outdated.merge_slice(Continuity { tail_revision: Some(8), ..right }, true, true);
    assert(admitted.complete && admitted.keep_tail && !unknown.complete && unknown.keep_tail && !stale.complete && !stale.keep_tail); // checks merged_slice as allocation_midnight_merge with check_merged_slice in sandbox_metrics::allocation::tests::midnight_split_cannot_use_an_empty_slice_to_bypass_the_tail_revision
}

} // verus!

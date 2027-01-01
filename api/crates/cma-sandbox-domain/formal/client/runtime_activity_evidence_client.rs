use cma_sandbox_domain::store::runtime_activity::evidence::*;
use cma_sandbox_domain::store::runtime_activity::rows::*;
use vstd::prelude::*;
use vstd::utf8::encode_utf8;

verus! {

pub open spec fn known_place(snapshot: ActivitySnapshotView<'_>) -> bool {
    &&& qualified_source(*snapshot.source) && activity_vector_rule(snapshot.vector, true)
    &&& snapshot.source.process_incarnation@ == snapshot.desktop.process_incarnation@
    &&& encode_utf8(snapshot.stamp.storage_incarnation@).len() == 8
    &&& encode_utf8(snapshot.desktop.tracking_incarnation@).len() == 8
    &&& snapshot.stamp.watermark_seconds == 1 && snapshot.stamp.capture_started_at_ms == 1_000
}

pub fn check_activity_snapshot(taken: &ActivitySnapshotView<'_>, slow: &ActivitySnapshotView<'_>)
    requires
        known_place(*taken), taken.stamp.capture_completed_at_ms == 6_000,
        known_place(*slow), slow.stamp.capture_completed_at_ms == 6_001,
{
    let valid = activity_snapshot_valid(taken);
    let late = activity_snapshot_valid(slow);
    let ghost exact = valid && !late;
    assert(exact); // checks activity_snapshot_rule with runtime_activity_evidence_client::check_activity_snapshot in runtime_activity::an_observation_has_one_source_and_a_short_capture
}

pub open spec fn no_active_row(vector: ActivityVectorRows<'_>) -> bool {
    &&& !vector.sandbox.active && vector.workspaces@.len() == 0 && vector.agents@.len() == 0
    &&& vector.command_orders@.len() == 0 && vector.commands@.len() == 0
    &&& vector.log_heads@.len() == 0 && vector.log_tails@.len() == 0 && vector.desktop_leases@.len() == 0
}

pub fn check_activity_snapshot_active(idle: &ActivitySnapshotView<'_>, open: &ActivitySnapshotView<'_>)
    requires
        no_active_row(idle.vector), idle.desktop.opening_or_open == 0,
        no_active_row(open.vector), open.desktop.opening_or_open == 1,
{
    let quiet = !activity_snapshot_active(idle);
    let active = activity_snapshot_active(open);
    let ghost exact = quiet && active;
    assert(exact); // checks activity_snapshot_active_rule with runtime_activity_evidence_client::check_activity_snapshot_active in runtime_activity::any_active_row_shows_activity
}

pub open spec fn same_place(first: ActivitySnapshotView<'_>, last: ActivitySnapshotView<'_>) -> bool {
    &&& *first.source == *last.source && *first.desktop == *last.desktop && first.vector == last.vector
    &&& first.stamp.watermark_seconds == 7 && first.stamp.watermark_increment == 2
    &&& last.stamp.watermark_seconds == 7
}

pub fn check_activity_unchanged(first: &ActivitySnapshotView<'_>, last: &ActivitySnapshotView<'_>, back: &ActivitySnapshotView<'_>, moved: &ActivitySnapshotView<'_>)
    requires
        same_place(*first, *last), last.stamp.watermark_increment == 2,
        first.stamp.storage_incarnation@ == last.stamp.storage_incarnation@,
        same_place(*first, *back), back.stamp.watermark_increment == 1,
        first.stamp.storage_incarnation@ == back.stamp.storage_incarnation@,
        same_place(*first, *moved), moved.stamp.watermark_increment == 2,
        first.stamp.storage_incarnation@ != moved.stamp.storage_incarnation@,
{
    let same = activity_unchanged_since(first, last);
    let earlier = activity_unchanged_since(first, back);
    let other = activity_unchanged_since(first, moved);
    let ghost exact = same && !earlier && !other;
    assert(exact); // checks activity_unchanged_rule with runtime_activity_evidence_client::check_activity_unchanged in runtime_activity::a_change_ends_the_quiet_period
}

pub fn check_activity_snapshots_match(left: &ActivitySnapshotView<'_>, right: &ActivitySnapshotView<'_>, later: &ActivitySnapshotView<'_>)
    requires
        same_place(*left, *right), left.stamp == right.stamp,
        same_place(*left, *later), later.stamp.watermark_increment == 3,
{
    let same = activity_snapshots_match(left, right);
    let changed = activity_snapshots_match(left, later);
    let ghost exact = same && !changed;
    assert(exact); // checks activity_snapshots_match_rule with runtime_activity_evidence_client::check_activity_snapshots_match in runtime_activity::two_stored_observations_are_compared_exactly
}

pub open spec fn quiet_pair(first: ActivitySnapshotView<'_>, last: ActivitySnapshotView<'_>) -> bool {
    &&& activity_snapshot_rule(first, true) && activity_snapshot_rule(last, true)
    &&& activity_unchanged_rule(first, last, true)
    &&& activity_snapshot_active_rule(first, false) && activity_snapshot_active_rule(last, false)
    &&& first.stamp.capture_completed_at_ms == 100_000 && last.stamp.capture_started_at_ms == 1_000_000
    &&& last.stamp.capture_completed_at_ms == 1_000_000 && last.source.clock_uncertainty_ms == 0
}

pub fn check_activity_quiet(first: &ActivitySnapshotView<'_>, last: &ActivitySnapshotView<'_>)
    requires quiet_pair(*first, *last),
{
    let fresh = activity_proof_quiet(1, first, last, 1_030_000);
    let stale = activity_proof_quiet(1, first, last, 1_030_001);
    let newer = activity_proof_quiet(2, first, last, 1_030_000);
    let ghost exact = fresh && !stale && !newer;
    assert(exact); // checks activity_quiet_rule with runtime_activity_evidence_client::check_activity_quiet in runtime_activity::a_quiet_period_is_proved_by_two_fresh_observations
}

pub fn check_activity_holds(first: &ActivitySnapshotView<'_>, last: &ActivitySnapshotView<'_>, current: &ActivitySnapshotView<'_>)
    requires
        quiet_pair(*first, *last),
        activity_snapshot_rule(*current, true), activity_unchanged_rule(*last, *current, true), activity_snapshot_active_rule(*current, false),
{
    let holds = activity_proof_holds(1, first, last, current, 1_030_000);
    let stale = activity_proof_holds(1, first, last, current, 1_030_001);
    let ghost exact = holds && !stale;
    assert(exact); // checks activity_holds_rule with runtime_activity_evidence_client::check_activity_holds in runtime_activity::a_proof_holds_while_nothing_changes
}

pub fn check_broken_current_refused(first: &ActivitySnapshotView<'_>, last: &ActivitySnapshotView<'_>, broken: &ActivitySnapshotView<'_>)
    requires
        quiet_pair(*first, *last),
        activity_snapshot_rule(*broken, false), activity_unchanged_rule(*last, *broken, true), activity_snapshot_active_rule(*broken, false),
{
    let refused = activity_proof_holds(1, first, last, broken, 1_030_000);
    assert(!refused);
}

} // verus!

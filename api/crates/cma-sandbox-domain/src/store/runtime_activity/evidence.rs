//! When two observations of a Sandbox prove a quiet period, and how long that proof holds.
use super::rows::{
    activity_vector_active, activity_vector_valid, activity_vectors_match, ActivityVectorRows,
};
use super::source::{
    activity_watermark_preserved, valid_activity_header, valid_activity_source_context,
    RuntimeActivityDesktop, RuntimeActivitySourceContext,
};
use super::window::{activity_window_is_current, RuntimeActivityStamp};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("evidence_spec.rs");

/// One borrowed observation with the time and the storage position it was taken at.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ActivitySnapshotView<'a> {
    pub source: &'a RuntimeActivitySourceContext,
    pub stamp: RuntimeActivityStamp<'a>,
    pub desktop: &'a RuntimeActivityDesktop,
    pub vector: ActivityVectorRows<'a>,
}

// Rule — An observation is complete when its source is qualified, its rows describe one whole Sandbox, and it was taken within five seconds by the process that tracks the desktops.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures activity_snapshot_rule(*snapshot, valid)))]
pub fn activity_snapshot_valid(snapshot: &ActivitySnapshotView<'_>) -> bool {
    let source = snapshot.source;
    let stamp = &snapshot.stamp;
    let names = [
        source.source_id.as_str(),
        source.adapter_version.as_str(),
        source.policy_id.as_str(),
        source.producer_id.as_str(),
        source.database_id.as_str(),
        source.api_image.as_str(),
        source.source_revision.as_str(),
        source.process_incarnation.as_str(),
    ];
    let qualified = valid_activity_source_context(
        source.serving_processes,
        source.replica_mode,
        source.clock_uncertainty_ms,
        &source.coverage,
        &names,
    );
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(names@[0]@ == source.source_id@ && names@[1]@ == source.adapter_version@);
        assert(names@[2]@ == source.policy_id@ && names@[3]@ == source.producer_id@);
        assert(names@[4]@ == source.database_id@ && names@[5]@ == source.api_image@);
        assert(names@[6]@ == source.source_revision@ && names@[7]@ == source.process_incarnation@);
        assert forall|i: int| 0 <= i < 8 implies activity_source_name_rule(#[trigger] names@[i], true) == source_name(names@[i]@) by {}
        if qualified_source(*source) {
            assert forall|i: int| 0 <= i < 8 implies activity_source_name_rule(#[trigger] names@[i], true) by {
                assert(i == 0 || i == 1 || i == 2 || i == 3 || i == 4 || i == 5 || i == 6 || i == 7);
            }
        }
        assert(qualified == qualified_source(*source));
    }
    qualified
        && activity_vector_valid(&snapshot.vector)
        && valid_activity_header(
            stamp.capture_started_at_ms,
            stamp.capture_completed_at_ms,
            stamp.watermark_seconds,
            stamp.storage_incarnation,
            source.process_incarnation.as_str(),
            snapshot.desktop.process_incarnation.as_str(),
            snapshot.desktop.tracking_incarnation.as_str(),
        )
}

// Rule — An observation shows activity when a desktop is open or opening, or when a row is active.
#[cfg_attr(verus_keep_ghost, verus_spec(active => ensures activity_snapshot_active_rule(*snapshot, active)))]
pub fn activity_snapshot_active(snapshot: &ActivitySnapshotView<'_>) -> bool {
    snapshot.desktop.opening_or_open != 0 || activity_vector_active(&snapshot.vector)
}

// Rule — Nothing changed between two observations when source, rows, desktops and storage are the same and the storage position did not go back.
#[cfg_attr(verus_keep_ghost, verus_spec(unchanged => ensures activity_unchanged_rule(*first, *last, unchanged)))]
pub fn activity_unchanged_since(
    first: &ActivitySnapshotView<'_>,
    last: &ActivitySnapshotView<'_>,
) -> bool {
    first.source.matches_observation(last.source)
        && activity_vectors_match(&first.vector, &last.vector)
        && first.desktop.matches_observation(last.desktop)
        && first.stamp.storage_incarnation == last.stamp.storage_incarnation
        && activity_watermark_preserved(
            first.stamp.watermark_seconds,
            first.stamp.watermark_increment,
            last.stamp.watermark_seconds,
            last.stamp.watermark_increment,
        )
}

// Rule — Two stored observations are the same when source, times, storage position, desktops and rows are the same.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures activity_snapshots_match_rule(*left, *right, same)))]
pub fn activity_snapshots_match(
    left: &ActivitySnapshotView<'_>,
    right: &ActivitySnapshotView<'_>,
) -> bool {
    left.stamp.matches_retained(&right.stamp)
        && left.source.matches_observation(right.source)
        && left.desktop.matches_observation(right.desktop)
        && activity_vectors_match(&left.vector, &right.vector)
}

// Rule — Two complete observations without activity and without a change prove a quiet period while the second one is fresh.
#[cfg_attr(verus_keep_ghost, verus_spec(quiet => ensures activity_quiet_rule(schema_version, *first, *last, at_ms, quiet)))]
pub fn activity_proof_quiet(
    schema_version: u32,
    first: &ActivitySnapshotView<'_>,
    last: &ActivitySnapshotView<'_>,
    at_ms: i64,
) -> bool {
    schema_version == 1
        && activity_snapshot_valid(first)
        && activity_snapshot_valid(last)
        && activity_unchanged_since(first, last)
        && !activity_snapshot_active(first)
        && !activity_snapshot_active(last)
        && activity_window_is_current(
            first.stamp.capture_completed_at_ms,
            last.stamp.capture_started_at_ms,
            last.stamp.capture_completed_at_ms,
            last.source.clock_uncertainty_ms,
            at_ms,
        )
}

// Rule — A proof still holds when the current observation is complete, without activity, and unchanged since the last one of the proof.
#[cfg_attr(verus_keep_ghost, verus_spec(holds => ensures activity_holds_rule(schema_version, *first, *last, *current, at_ms, holds)))]
pub fn activity_proof_holds(
    schema_version: u32,
    first: &ActivitySnapshotView<'_>,
    last: &ActivitySnapshotView<'_>,
    current: &ActivitySnapshotView<'_>,
    at_ms: i64,
) -> bool {
    activity_proof_quiet(schema_version, first, last, at_ms)
        && activity_snapshot_valid(current)
        && activity_unchanged_since(last, current)
        && !activity_snapshot_active(current)
}

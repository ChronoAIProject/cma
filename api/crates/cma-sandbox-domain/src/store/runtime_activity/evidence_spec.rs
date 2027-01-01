use super::rows::{activity_vector_active_rule, activity_vector_rule, activity_vectors_match_rule};
use super::source::{
    activity_desktop_equality_rule, activity_printable, activity_source_equality_rule,
    activity_source_name_rule, activity_watermark_rule, RuntimeActivityCoverage,
};
use super::window::{activity_window_rule, retained_activity_stamp_rule};
use vstd::string::StringSliceAdditionalSpecFns;
use vstd::utf8::encode_utf8;

verus! {

pub open spec fn source_name(name: Seq<char>) -> bool {
    &&& encode_utf8(name).len() <= 512
    &&& exists|i: int| 0 <= i < name.len() && !(#[trigger] name[i]).is_whitespace()
    &&& forall|i: int| 0 <= i < name.len() ==> activity_printable(#[trigger] name[i])
}

pub open spec fn qualified_source(source: RuntimeActivitySourceContext) -> bool {
    &&& source.serving_processes == 1 && !source.replica_mode && source.clock_uncertainty_ms <= 1_000
    &&& !(source.coverage is Unqualified)
    &&& source_name(source.source_id@) && source_name(source.adapter_version@)
    &&& source_name(source.policy_id@) && source_name(source.producer_id@)
    &&& source_name(source.database_id@) && source_name(source.api_image@)
    &&& source_name(source.source_revision@) && source_name(source.process_incarnation@)
}

pub open spec fn incarnation(text: Seq<char>) -> bool {
    0 < encode_utf8(text).len() <= 512
}

pub open spec fn activity_snapshot_rule(snapshot: ActivitySnapshotView<'_>, valid: bool) -> bool {
    let start = snapshot.stamp.capture_started_at_ms;
    let end = snapshot.stamp.capture_completed_at_ms;
    let taken = 0 < start <= end && end as int - start as int <= 5_000 && snapshot.stamp.watermark_seconds > 0;
    let bound = snapshot.source.process_incarnation@ == snapshot.desktop.process_incarnation@
        && incarnation(snapshot.stamp.storage_incarnation@) && incarnation(snapshot.desktop.tracking_incarnation@);
    valid == (qualified_source(*snapshot.source) && activity_vector_rule(snapshot.vector, true) && taken && bound)
}

pub open spec fn activity_snapshot_active_rule(snapshot: ActivitySnapshotView<'_>, active: bool) -> bool {
    !active == (snapshot.desktop.opening_or_open == 0 && activity_vector_active_rule(snapshot.vector, false))
}

pub open spec fn activity_unchanged_rule(
    first: ActivitySnapshotView<'_>, last: ActivitySnapshotView<'_>, unchanged: bool,
) -> bool {
    unchanged == (activity_source_equality_rule(first.source, last.source, true)
        && activity_vectors_match_rule(first.vector, last.vector, true)
        && activity_desktop_equality_rule(first.desktop, last.desktop, true)
        && first.stamp.storage_incarnation@ == last.stamp.storage_incarnation@
        && activity_watermark_rule(
            first.stamp.watermark_seconds, first.stamp.watermark_increment,
            last.stamp.watermark_seconds, last.stamp.watermark_increment, true))
}

pub open spec fn activity_snapshots_match_rule(
    left: ActivitySnapshotView<'_>, right: ActivitySnapshotView<'_>, same: bool,
) -> bool {
    same == (retained_activity_stamp_rule(&left.stamp, &right.stamp, true)
        && activity_source_equality_rule(left.source, right.source, true)
        && activity_desktop_equality_rule(left.desktop, right.desktop, true)
        && activity_vectors_match_rule(left.vector, right.vector, true))
}

pub open spec fn activity_quiet_rule(
    schema_version: u32, first: ActivitySnapshotView<'_>, last: ActivitySnapshotView<'_>, at_ms: i64, quiet: bool,
) -> bool {
    quiet == (schema_version == 1
        && activity_snapshot_rule(first, true)
        && activity_snapshot_rule(last, true)
        && activity_unchanged_rule(first, last, true)
        && activity_snapshot_active_rule(first, false)
        && activity_snapshot_active_rule(last, false)
        && activity_window_rule(
            first.stamp.capture_completed_at_ms, last.stamp.capture_started_at_ms,
            last.stamp.capture_completed_at_ms, last.source.clock_uncertainty_ms, at_ms, true))
}

pub open spec fn activity_holds_rule(
    schema_version: u32, first: ActivitySnapshotView<'_>, last: ActivitySnapshotView<'_>,
    current: ActivitySnapshotView<'_>, at_ms: i64, holds: bool,
) -> bool {
    holds == (activity_quiet_rule(schema_version, first, last, at_ms, true)
        && activity_snapshot_rule(current, true)
        && activity_unchanged_rule(last, current, true)
        && activity_snapshot_active_rule(current, false))
}

} // verus!

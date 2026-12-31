//! Qualification of retained native snapshot evidence.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("native_home_snapshot_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures snapshot_retains_evidence_rule(previous, current, result)))]
pub fn snapshot_retains_evidence(previous: Option<&str>, current: Option<&str>) -> bool {
    match previous {
        None => true,
        Some(previous) => matches!(current, Some(current) if previous == current),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures snapshot_ready_progress_rule(previous, current, result)))]
pub fn snapshot_ready_progress(previous: bool, current: bool) -> bool {
    !previous || current
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures snapshot_requires_source_rule(creation_time, result)))]
pub fn snapshot_requires_source(creation_time: Option<&str>) -> bool {
    creation_time.is_none()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SnapshotContentLookup<'a> {
    Named(&'a str),
    Pending,
    MissingReadyContent,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures snapshot_content_lookup_rule(content, ready, result)))]
pub fn snapshot_content_lookup(content: Option<&str>, ready: bool) -> SnapshotContentLookup<'_> {
    match content {
        Some(content) => SnapshotContentLookup::Named(content),
        None if ready => SnapshotContentLookup::MissingReadyContent,
        None => SnapshotContentLookup::Pending,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures snapshot_has_ready_handle_rule(ready, handle, result)))]
pub fn snapshot_has_ready_handle(ready: bool, handle: Option<&str>) -> bool {
    !ready || handle.is_some()
}

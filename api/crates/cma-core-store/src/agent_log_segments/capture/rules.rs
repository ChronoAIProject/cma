//! Which source a capture reads, within which bounds, and where the capture may be used again.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// An export verifies its source under its own ceiling before the tail query. The download
/// is separately limited after projecting the verified page.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const EXPORT_TAIL_ENTRIES: i64 = 1_024;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const EXPORT_TAIL_BYTES: i64 = 8 * 1024 * 1024;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureMode {
    Snapshot,
    PrivacyExport,
    /// Transaction capture requires the exclusive scope, so a raw session is refused.
    Transaction,
}

/// A raw session captures only a snapshot or an export.
#[cfg_attr(verus_keep_ghost, verus_spec(permitted => ensures
    capture_mode_rule(mode, permitted),
))]
pub fn permits_session(mode: CaptureMode) -> bool {
    matches!(mode, CaptureMode::Snapshot | CaptureMode::PrivacyExport)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CaptureSource {
    Refused,
    Legacy,
    Segmented,
    Export,
}

/// An export needs a segmented log. Every other capture follows the stored format.
#[cfg_attr(verus_keep_ghost, verus_spec(source => ensures
    capture_source_rule(mode, format, source),
))]
pub fn capture_source<T>(mode: CaptureMode, format: Option<&T>) -> CaptureSource {
    match (matches!(mode, CaptureMode::PrivacyExport), format) {
        (true, None) => CaptureSource::Refused,
        (true, Some(_)) => CaptureSource::Export,
        (false, None) => CaptureSource::Legacy,
        (false, Some(_)) => CaptureSource::Segmented,
    }
}

/// The session, snapshot time and database of a capture.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SnapshotStamp<'a, S> {
    pub session: &'a S,
    pub time: Option<(u32, u32)>,
    pub database: &'a str,
}

/// Points of a snapshot are read only in the same session at the same pinned time.
#[cfg_attr(verus_keep_ghost, verus_spec(same =>
    requires forall |left: &'a S, right: &'a S| #[trigger] equal.requires((left, right)),
    ensures capture_snapshot_rule(mode, &captured, &current, equal, same),
))]
pub fn snapshot_matches<'a, S, F: Fn(&'a S, &'a S) -> bool>(
    mode: CaptureMode,
    captured: SnapshotStamp<'a, S>,
    current: SnapshotStamp<'a, S>,
    equal: F,
) -> bool {
    let (Some(at), Some(now)) = (captured.time, current.time) else {
        return false;
    };
    matches!(mode, CaptureMode::Snapshot)
        && equal(current.session, captured.session)
        && at.0 == now.0
        && at.1 == now.1
        && current.database == captured.database
}

/// A transaction capture belongs to one database.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures
    capture_database_rule(captured, current, same),
))]
pub fn database_matches(captured: &str, current: &str) -> bool {
    current == captured
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureLimit {
    Standard,
    Export,
    Preview,
}

/// Only an export bounds the active rows before the Head is accepted.
#[cfg_attr(verus_keep_ghost, verus_spec(limit => ensures
    capture_head_limit_rule(kind, limit),
))]
pub fn head_limit(kind: CaptureLimit) -> Option<(i64, i64)> {
    match kind {
        CaptureLimit::Export => Some((EXPORT_TAIL_ENTRIES, EXPORT_TAIL_BYTES)),
        CaptureLimit::Standard | CaptureLimit::Preview => None,
    }
}

/// The storage limits of one segment and of one preview.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct StorageLimits {
    pub entries: i64,
    pub bytes: i64,
    pub preview_bytes: i64,
}

/// The entries and bytes that the active tail may use.
#[cfg_attr(verus_keep_ghost, verus_spec(limit => ensures
    capture_tail_limit_rule(kind, active_count, &storage, limit),
))]
pub fn tail_limit(kind: CaptureLimit, active_count: i64, storage: StorageLimits) -> (i64, i64) {
    match kind {
        CaptureLimit::Standard => (storage.entries, storage.bytes),
        CaptureLimit::Export => (active_count, EXPORT_TAIL_BYTES),
        CaptureLimit::Preview => (active_count, storage.preview_bytes),
    }
}

/// A stored certificate replaces the tail read only in a standard capture.
#[cfg_attr(verus_keep_ghost, verus_spec(used => ensures
    capture_certificate_rule(kind, proofs, used),
))]
pub fn uses_certificate(kind: CaptureLimit, proofs: bool) -> bool {
    proofs && matches!(kind, CaptureLimit::Standard)
}

/// An empty log has no latest row to read.
#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures
    capture_latest_rule(through, read),
))]
pub fn reads_latest(through: u64) -> bool {
    through > 0
}

use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn capture_mode_rule(mode: CaptureMode, permitted: bool) -> bool {
    permitted == !(mode is Transaction)
}

pub open spec fn capture_source_rule<T>(mode: CaptureMode, format: Option<&T>, source: CaptureSource) -> bool {
    source == if mode is PrivacyExport {
        if format is Some { CaptureSource::Export } else { CaptureSource::Refused }
    } else if format is Some { CaptureSource::Segmented } else { CaptureSource::Legacy }
}

#[verifier::prophetic]
pub open spec fn capture_snapshot_answers_once<'a, S, F: Fn(&'a S, &'a S) -> bool>(
    mode: CaptureMode, captured: &SnapshotStamp<'a, S>, current: &SnapshotStamp<'a, S>, equal: F,
) -> bool {
    mode is Snapshot && captured.time is Some && current.time is Some
        ==> crate::rules::answers_one_result_for(equal, current.session, captured.session)
}

#[verifier::prophetic]
pub open spec fn capture_snapshot_rule<'a, S, F: Fn(&'a S, &'a S) -> bool>(
    mode: CaptureMode, captured: &SnapshotStamp<'a, S>, current: &SnapshotStamp<'a, S>, equal: F, same: bool,
) -> bool {
    let stamped = mode is Snapshot && captured.time is Some && captured.time == current.time;
    if same {
        stamped && current.database@ == captured.database@ && equal.ensures((current.session, captured.session), true)
    } else {
        !stamped || current.database@ != captured.database@ || equal.ensures((current.session, captured.session), false)
    }
}

pub open spec fn capture_database_rule(captured: &str, current: &str, same: bool) -> bool {
    same == (captured@ == current@)
}

pub open spec fn capture_head_limit_rule(kind: CaptureLimit, limit: Option<(i64, i64)>) -> bool {
    limit == if kind is Export { Some((1024i64, 8388608i64)) } else { None }
}

pub open spec fn capture_tail_limit_rule(kind: CaptureLimit, active_count: i64, storage: &StorageLimits, limit: (i64, i64)) -> bool {
    limit == match kind {
        CaptureLimit::Standard => (storage.entries, storage.bytes),
        CaptureLimit::Export => (active_count, 8388608i64),
        CaptureLimit::Preview => (active_count, storage.preview_bytes),
    }
}

pub open spec fn capture_certificate_rule(kind: CaptureLimit, proofs: bool, used: bool) -> bool {
    used == (proofs && kind is Standard)
}

pub open spec fn capture_latest_rule(through: u64, read: bool) -> bool {
    read == (through != 0)
}

}

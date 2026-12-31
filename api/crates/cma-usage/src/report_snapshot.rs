use crate::sandbox_metrics::MetricsError;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("report_snapshot_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SnapshotError {
    Expired,
    Unavailable,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    report_snapshot_error_rule(error, result)
))]
pub fn snapshot_error(error: SnapshotError) -> MetricsError {
    match error {
        SnapshotError::Expired => MetricsError::Expired,
        SnapshotError::Unavailable => MetricsError::Unavailable,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum RetirementDeadline {
    Absent,
    Invalid,
    At(i64),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    initial_clock_rule(expires, primary, retirement, result)
))]
pub fn initial_clock(expires: u64, primary: Option<u64>, retirement: RetirementDeadline) -> bool {
    match primary {
        None => !matches!(retirement, RetirementDeadline::Invalid),
        Some(at) => expires > at && matches!(retirement, RetirementDeadline::At(_)),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    initial_lifetime_rule(expires, at, retirement, retirement_at, result)
))]
pub fn initial_lifetime(
    expires: u64,
    at: u64,
    retirement: RetirementDeadline,
    retirement_at: u64,
) -> Result<(), SnapshotError> {
    if matches!(retirement, RetirementDeadline::Invalid) {
        Err(SnapshotError::Unavailable)
    } else if expires <= at
        || matches!(retirement, RetirementDeadline::At(deadline) if deadline <= retirement_at as i64)
    {
        Err(SnapshotError::Expired)
    } else {
        Ok(())
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    retained_lifetime_rule(retired, expires, at, retirement, result)
))]
pub fn retained_lifetime(
    retired: bool,
    expires: u64,
    at: u64,
    retirement: RetirementDeadline,
) -> Result<(), SnapshotError> {
    if retired || expires <= at {
        return Err(SnapshotError::Expired);
    }
    match retirement {
        RetirementDeadline::Invalid => Err(SnapshotError::Unavailable),
        RetirementDeadline::At(deadline) if deadline <= at as i64 => Err(SnapshotError::Expired),
        _ => Ok(()),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SnapshotKind {
    Ordinary,
    Retained,
    Foreign,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReadyState {
    Ready,
    ViewReady,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const VIEW_KIND: &str = "retained_view_v1";

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    report_snapshot_kind_rule(kind, result)
))]
pub fn report_snapshot_kind(kind: Option<Option<&str>>) -> SnapshotKind {
    match kind {
        None => SnapshotKind::Ordinary,
        Some(kind) if matches!(kind, Some(value) if value == VIEW_KIND) => SnapshotKind::Retained,
        _ => SnapshotKind::Foreign,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    report_snapshot_state_rule(state, result)
))]
pub fn report_snapshot_state(state: Option<&str>) -> ReadyState {
    if matches!(state, Some(value) if value == "ready") {
        ReadyState::Ready
    } else if matches!(state, Some(value) if value == "view_ready") {
        ReadyState::ViewReady
    } else {
        ReadyState::Other
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    report_snapshot_retired_rule(state, result)
))]
pub fn report_snapshot_retired(state: Option<&str>) -> bool {
    matches!(state, Some(value) if value == "retired")
        || matches!(state, Some(value) if value == "view_retired")
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    report_snapshot_deadline_rule(deadline, result)
))]
pub fn report_snapshot_deadline(deadline: Option<Option<i64>>) -> RetirementDeadline {
    match deadline {
        None => RetirementDeadline::Absent,
        Some(None) => RetirementDeadline::Invalid,
        Some(Some(at)) => RetirementDeadline::At(at),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SnapshotKey<'a> {
    pub report: &'a str,
    pub principal: &'a str,
    pub admin: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    snapshot_key_rule(report, principal, admin, &result)
))]
pub fn snapshot_key<'a>(report: &'a str, principal: &'a str, admin: bool) -> SnapshotKey<'a> {
    SnapshotKey {
        report,
        principal,
        admin,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    snapshot_available_rule(invalidated, result)
))]
pub fn snapshot_available(invalidated: bool) -> Result<(), SnapshotError> {
    if invalidated {
        Err(SnapshotError::Unavailable)
    } else {
        Ok(())
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    projection_membership_rule(kind, result)
))]
pub fn projection_membership_required(kind: SnapshotKind) -> bool {
    matches!(kind, SnapshotKind::Ordinary)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SnapshotDescriptor {
    pub status_ready: bool,
    pub complete: bool,
    pub has_summary: bool,
    pub expires: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReadyJob {
    pub state: ReadyState,
    pub lease_until: Option<i64>,
    pub generation: Option<i64>,
    pub logical_expires_at: Option<i64>,
    pub retain_until: Option<Option<i64>>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    ready_job_rule(job, descriptor, retained, result)
))]
pub fn ready_job(job: &ReadyJob, descriptor: &SnapshotDescriptor, retained: bool) -> bool {
    let expires = descriptor.expires as i64;
    descriptor.status_ready
        && descriptor.complete
        && descriptor.has_summary
        && matches!(
            (&job.state, retained),
            (ReadyState::Ready, false) | (ReadyState::ViewReady, true)
        )
        && job.lease_until == Some(0)
        && matches!(job.generation, Some(value) if value > 0)
        && job.logical_expires_at == Some(expires)
        && if retained {
            job.retain_until == Some(Some(expires))
        } else {
            job.retain_until.is_none()
        }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetainedNamespace {
    Ordinary,
    CompareRecord,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    initial_namespace_rule(kind, job, descriptor, deadline, result)
))]
pub fn initial_namespace(
    kind: SnapshotKind,
    job: &ReadyJob,
    descriptor: &SnapshotDescriptor,
    deadline: RetirementDeadline,
) -> bool {
    match kind {
        SnapshotKind::Ordinary => ready_job(job, descriptor, false),
        SnapshotKind::Retained => {
            ready_job(job, descriptor, true) && matches!(deadline, RetirementDeadline::At(_))
        }
        SnapshotKind::Foreign => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    retained_namespace_rule(kind, job, descriptor, result)
))]
pub fn retained_namespace(
    kind: SnapshotKind,
    job: &ReadyJob,
    descriptor: &SnapshotDescriptor,
) -> Result<RetainedNamespace, SnapshotError> {
    match kind {
        SnapshotKind::Ordinary
            if job.retain_until.is_none() && matches!(job.state, ReadyState::Ready) =>
        {
            Ok(RetainedNamespace::Ordinary)
        }
        SnapshotKind::Retained if ready_job(job, descriptor, true) => {
            Ok(RetainedNamespace::CompareRecord)
        }
        _ => Err(SnapshotError::Unavailable),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    snapshot_count_bounds_rule(sandboxes, rows, charts, result)
))]
pub fn snapshot_count_bounds(
    sandboxes: u64,
    rows: i64,
    charts: i64,
) -> Result<(u64, u64), SnapshotError> {
    if rows < 0 || rows as u64 != sandboxes {
        return Err(SnapshotError::Unavailable);
    }
    let minimum_charts = rows.checked_mul(3).ok_or(SnapshotError::Unavailable)?;
    if charts < minimum_charts {
        return Err(SnapshotError::Unavailable);
    }
    let row_limit = rows.checked_add(1).ok_or(SnapshotError::Unavailable)?;
    let chart_limit = charts.checked_add(1).ok_or(SnapshotError::Unavailable)?;
    Ok((row_limit as u64, chart_limit as u64))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    projection_head_rule(projected, generation, manifest, invalidated, result)
))]
pub fn projection_head(
    projected: Option<Option<i64>>,
    generation: Option<i64>,
    manifest: bool,
    invalidated: bool,
) -> Result<Option<i64>, SnapshotError> {
    match (projected, generation) {
        (None, _) => Ok(None),
        (Some(Some(value)), Some(generation))
            if value == generation && manifest && !invalidated =>
        {
            Ok(Some(generation))
        }
        _ => Err(SnapshotError::Unavailable),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SnapshotVersion {
    pub generation: Option<i64>,
    pub rows: Option<i64>,
    pub charts: Option<i64>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    snapshot_recheck_rule(before, after, result)
))]
pub fn snapshot_recheck(before: &SnapshotVersion, after: &SnapshotVersion) -> bool {
    before.generation == after.generation
        && before.rows == after.rows
        && before.charts == after.charts
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    snapshot_generation_matches_rule(before, after, result)
))]
pub fn snapshot_generation_matches(before: Option<i64>, after: Option<i64>) -> bool {
    before == after
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    snapshot_count_matches_rule(expected, actual, result)
))]
pub fn snapshot_count_matches(expected: i64, actual: u64) -> bool {
    actual == expected as u64
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    snapshot_family_rule(families, requested, result)
))]
pub fn snapshot_family(families: &[String], requested: &str) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= families.len(),
            forall |i: int| 0 <= i < index ==> (#[trigger] families@[i])@ != requested@,
        decreases families.len() - index
    ))]
    while index < families.len() {
        if families[index].as_str() == requested {
            return true;
        }
        index += 1;
    }
    false
}

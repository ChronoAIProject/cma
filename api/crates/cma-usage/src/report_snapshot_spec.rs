use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn report_snapshot_error_rule(error: SnapshotError, result: MetricsError) -> bool {
    &&& (result is Expired) <==> (error is Expired)
    &&& (result is Unavailable) <==> (error is Unavailable)
}

pub open spec fn initial_lifetime_rule(
    expires: u64, at: u64, retirement: RetirementDeadline, retirement_at: u64,
    result: Result<(), SnapshotError>,
) -> bool {
    let elapsed = expires <= at || (retirement matches RetirementDeadline::At(deadline)
        && deadline <= retirement_at as i64);
    match result {
        Err(SnapshotError::Unavailable) => retirement is Invalid,
        Err(SnapshotError::Expired) => !(retirement is Invalid) && elapsed,
        Ok(()) => !(retirement is Invalid) && !elapsed,
    }
}

pub open spec fn retained_lifetime_rule(
    retired: bool, expires: u64, at: u64, retirement: RetirementDeadline,
    result: Result<(), SnapshotError>,
) -> bool {
    let elapsed = retired || expires <= at || (retirement matches RetirementDeadline::At(deadline)
        && deadline <= at as i64);
    match result {
        Err(SnapshotError::Unavailable) => !elapsed && retirement is Invalid,
        Err(SnapshotError::Expired) => elapsed,
        Ok(()) => !elapsed && !(retirement is Invalid),
    }
}

pub open spec fn report_snapshot_kind_rule(
    kind: Option<Option<&str>>, result: SnapshotKind,
) -> bool {
    let retained = kind matches Some(Some(text)) && text.spec_bytes() == VIEW_KIND.spec_bytes();
    match result {
        SnapshotKind::Ordinary => kind.is_none(),
        SnapshotKind::Retained => retained,
        SnapshotKind::Foreign => kind.is_some() && !retained,
    }
}

pub open spec fn report_snapshot_state_rule(state: Option<&str>, result: ReadyState) -> bool {
    let ordinary = state matches Some(text) && text.spec_bytes() == "ready".spec_bytes();
    let retained = state matches Some(text) && text.spec_bytes() == "view_ready".spec_bytes();
    match result {
        ReadyState::Ready => ordinary,
        ReadyState::ViewReady => retained && !ordinary,
        ReadyState::Other => !ordinary && !retained,
    }
}

pub open spec fn report_snapshot_retired_rule(state: Option<&str>, result: bool) -> bool {
    result <==> (state matches Some(text) && (text.spec_bytes() == "retired".spec_bytes() || text.spec_bytes() == "view_retired".spec_bytes()))
}

pub open spec fn report_snapshot_deadline_rule(
    deadline: Option<Option<i64>>, result: RetirementDeadline,
) -> bool {
    match result {
        RetirementDeadline::Absent => deadline.is_none(),
        RetirementDeadline::Invalid => deadline == Some(None),
        RetirementDeadline::At(at) => deadline == Some(Some(at)),
    }
}

pub open spec fn ready_job_rule(
    job: &ReadyJob, descriptor_ready: bool, retained: bool, expires: u64, accepted: bool,
) -> bool {
    accepted <==> descriptor_ready
        && (if retained { job.state is ViewReady } else { job.state is Ready })
        && job.lease_until == Some(0)
        && (job.generation matches Some(generation) && generation >= 1)
        && job.logical_expires_at == Some(expires as i64)
        && (if retained { job.retain_until == Some(Some(expires as i64)) }
            else { job.retain_until.is_none() })
}

pub open spec fn retained_namespace_rule(
    kind: SnapshotKind, job: &ReadyJob, view_ready: bool,
    result: Result<RetainedNamespace, SnapshotError>,
) -> bool {
    let ordinary = kind is Ordinary && job.state is Ready && job.retain_until.is_none();
    match result {
        Ok(RetainedNamespace::Ordinary) => ordinary,
        Ok(RetainedNamespace::CompareRecord) => kind is Retained && view_ready,
        Err(reason) => reason is Unavailable && !ordinary && !(kind is Retained && view_ready),
    }
}

pub open spec fn initial_namespace_rule(
    kind: SnapshotKind, ready: bool, deadline: RetirementDeadline, accepted: bool,
) -> bool {
    accepted <==> ready && (kind is Ordinary || (kind is Retained && deadline is At))
}

pub open spec fn snapshot_count_bounds_rule(
    sandboxes: u64, rows: i64, charts: i64, result: Result<(u64, u64), SnapshotError>,
) -> bool {
    let eligible = rows as int == sandboxes as int && charts as int >= 3 * rows as int
        && charts < i64::MAX && rows < i64::MAX;
    match result {
        Ok((row_limit, chart_limit)) => eligible
            && row_limit as int == rows as int + 1 && chart_limit as int == charts as int + 1,
        Err(reason) => reason is Unavailable && !eligible,
    }
}

pub open spec fn projection_head_rule(
    projected: Option<Option<i64>>, generation: Option<i64>, manifest: bool, invalidated: bool,
    result: Result<Option<i64>, SnapshotError>,
) -> bool {
    let matches_head = generation.is_some() && projected == Some(generation) && manifest && !invalidated;
    match result {
        Ok(None) => projected.is_none(),
        Ok(Some(value)) => matches_head && generation == Some(value),
        Err(reason) => reason is Unavailable && projected.is_some() && !matches_head,
    }
}

pub open spec fn snapshot_recheck_rule(
    before: &SnapshotVersion, after: &SnapshotVersion, accepted: bool,
) -> bool {
    !accepted <==> before.generation != after.generation || before.rows != after.rows
        || before.charts != after.charts
}

pub open spec fn snapshot_generation_matches_rule(
    before: Option<i64>, after: Option<i64>, accepted: bool,
) -> bool {
    match before {
        None => accepted == after.is_none(),
        Some(initial) => accepted == (after matches Some(current) && current == initial),
    }
}

}

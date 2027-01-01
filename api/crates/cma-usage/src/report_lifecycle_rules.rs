//! Reporting status, live ownership and lifecycle projections.
use cma_sandbox_domain::lease::MajorOpKind;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("report_lifecycle_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReportStatusClass {
    Known(&'static str),
    Unavailable,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct LiveStatus<'a> {
    pub owner: &'a str,
    pub status: &'static str,
    pub parked: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(class => ensures inventory_status_rule(owner, retained, quarantined, live, class)))]
pub fn inventory_status(
    owner: &str,
    retained: &str,
    quarantined: bool,
    live: Option<LiveStatus<'_>>,
) -> ReportStatusClass {
    if quarantined {
        return ReportStatusClass::Unavailable;
    }
    if let Some(live) = live {
        if live.owner == owner {
            return ReportStatusClass::Known(if live.parked { "failed" } else { live.status });
        }
    }
    if retained == "retired" {
        ReportStatusClass::Known("retired")
    } else {
        ReportStatusClass::Unavailable
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl ReportStatusClass {
    #[cfg_attr(verus_keep_ghost, verus_spec(matched => ensures status_filter_rule(self, wanted, matched)))]
    pub fn matches_filter(self, wanted: &str) -> bool {
        matches!(self, Self::Known(status) if status == wanted)
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(key => ensures status_sort_key_rule(self, key)))]
    pub fn sort_key(self) -> &'static str {
        match self {
            Self::Known(status) => status,
            Self::Unavailable => "unavailable",
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetainedLifecycle<'a> {
    pub authoritative: bool,
    pub status: Option<&'a str>,
    pub parked: Option<bool>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(key => ensures retained_status_sort_rule(row_status, lifecycle, key)))]
pub fn retained_status_sort<'a>(
    row_status: &'a str,
    lifecycle: Option<RetainedLifecycle<'a>>,
) -> &'a str {
    match lifecycle {
        Some(lifecycle) if !lifecycle.authoritative => "unavailable",
        Some(lifecycle) if lifecycle.parked == Some(true) => "failed",
        Some(lifecycle) => lifecycle.status.unwrap_or(row_status),
        None => row_status,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LiveObservation<'a> {
    Absent,
    Unavailable,
    Read(LiveStatus<'a>, Option<MajorOpKind>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RowLifecycle {
    Current {
        status: &'static str,
        parked: bool,
        purpose: Option<&'static str>,
    },
    Retired,
    Unavailable,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures row_lifecycle_rule(owner, retained, observation, &plan)))]
pub fn row_lifecycle(
    owner: &str,
    retained: &str,
    observation: LiveObservation<'_>,
) -> RowLifecycle {
    match observation {
        LiveObservation::Read(live, kind) if live.owner == owner => RowLifecycle::Current {
            status: live.status,
            parked: live.parked,
            purpose: report_operation_purpose(kind),
        },
        LiveObservation::Absent if retained == "retired" => RowLifecycle::Retired,
        _ => RowLifecycle::Unavailable,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(purpose => ensures report_operation_purpose_rule(kind, purpose)))]
pub fn report_operation_purpose(kind: Option<MajorOpKind>) -> Option<&'static str> {
    match kind {
        Some(MajorOpKind::PauseSandbox) => Some("pause"),
        Some(MajorOpKind::ReviveSandbox) => Some("revive"),
        Some(MajorOpKind::UpdateSandboxImage) => Some("image_rotation"),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(batch => ensures lifecycle_batch_size_rule(rows, batch)))]
pub fn lifecycle_batch_size(rows: usize) -> u32 {
    if rows <= u32::MAX as usize {
        rows as u32
    } else {
        200
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures hydration_has_rows_rule(rows, read)))]
pub fn hydration_has_rows(rows: usize) -> bool {
    rows != 0
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures hydration_reply_rule(answer, result)))]
pub fn hydration_reply<T, E, F>(answer: Result<Result<T, E>, F>) -> Option<T> {
    match answer {
        Ok(Ok(observed)) => Some(observed),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum HydrationSource<'a> {
    Hold(&'a str),
    Decode(&'a str),
}

#[cfg_attr(verus_keep_ghost, verus_spec(source => ensures hydration_source_rule(id, quarantined, &source)))]
pub fn hydration_source(id: Option<&str>, quarantined: bool) -> Option<HydrationSource<'_>> {
    let id = id?;
    Some(if quarantined {
        HydrationSource::Hold(id)
    } else {
        HydrationSource::Decode(id)
    })
}

//! Accounting decisions for the half-open allocation projection.
use super::midnight::{Continuity, EventScope, RevisionEdge};
use super::revision_chain::RevisionChain;
use crate::sandbox_metrics::Range;
use crate::sandbox_usage::{Allocation, SandboxUsage, UsageEvent};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("projection_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(window =>
    ensures projection_window_rule(requested, created_at, window),
))]
pub fn projection_window(requested: Range, created_at: u64) -> Range {
    Range {
        from: requested.from.max(created_at),
        to: requested.to,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum EventAccounting {
    Rejected,
    Empty,
    Accrue { span: Range, seconds: u64, gap: u64 },
}

#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    ensures event_accounting_rule(
        *old(continuity), *old(revisions), state, event, window, end,
        *final(continuity), *final(revisions), action,
    ),
))]
pub fn account_event(
    continuity: &mut Continuity,
    revisions: &mut RevisionChain,
    state: &SandboxUsage,
    event: &UsageEvent,
    window: Range,
    end: u64,
) -> EventAccounting {
    let edge = RevisionEdge {
        revision: event.revision,
        start: event.started_at,
        end: event.ended_at,
    };
    if !continuity.observe(
        state.created_at,
        edge,
        EventScope {
            sandbox: state.sandbox_id.0.as_str(),
            owner: state.owner.0.as_str(),
        },
        EventScope {
            sandbox: event.sandbox_id.0.as_str(),
            owner: event.owner.0.as_str(),
        },
        end,
        event.kind,
    ) {
        return EventAccounting::Rejected;
    }
    let span = Range {
        from: edge.start,
        to: edge.end,
    }
    .intersect(window);
    let seconds = span.seconds();
    *revisions = revisions.observe(
        window.from,
        window.to,
        event.started_at,
        event.ended_at,
        event.revision,
    );
    if seconds == 0 {
        EventAccounting::Empty
    } else {
        EventAccounting::Accrue {
            span,
            seconds,
            gap: span.from.saturating_sub(end),
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct TailAccounting {
    pub span: Range,
    pub seconds: u64,
    pub gap: u64,
    pub fallback_gap: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures tail_accounting_rule(state, requested, end, revisions, plan),
))]
pub fn account_tail(
    state: &SandboxUsage,
    requested: Range,
    end: u64,
    revisions: RevisionChain,
) -> Option<TailAccounting> {
    let span = Range {
        from: state.last_observed_at,
        to: requested.to,
    }
    .intersect(requested);
    let seconds = span.seconds();
    if seconds > 0 && span.from >= end {
        match revisions.last {
            Some(revision) if revision != state.revision => return None,
            _ => (),
        }
        return Some(TailAccounting {
            span,
            seconds,
            gap: span.from.saturating_sub(end),
            fallback_gap: requested.to.saturating_sub(end),
        });
    }
    None
}

#[cfg_attr(verus_keep_ghost, verus_spec(complete =>
    ensures completed_projection_rule(
        accepted, revisions, unknown, start, tracking_started, lifecycle_complete, complete,
    ),
))]
pub fn complete_projection(
    accepted: bool,
    revisions: RevisionChain,
    unknown: u64,
    start: u64,
    tracking_started: u64,
    lifecycle_complete: bool,
) -> bool {
    accepted && revisions.complete(unknown) && (start >= tracking_started || lifecycle_complete)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ExpectationInput {
    pub span: Range,
    pub running: Option<bool>,
    pub home: Option<bool>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ExpectationPlan {
    Keep,
    Extend(u64),
    Push(ExpectationInput),
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures expectation_plan_rule(previous, from, to, allocation, plan),
))]
pub fn expectation_plan(
    previous: Option<ExpectationInput>,
    from: u64,
    to: u64,
    allocation: Option<&Allocation>,
) -> ExpectationPlan {
    if from >= to {
        return ExpectationPlan::Keep;
    }
    let (running, home) = match allocation {
        Some(allocation) => (Some(allocation.running), Some(allocation.disk_gib > 0)),
        None => (None, None),
    };
    if let Some(previous) = previous {
        if previous.span.to == from && previous.running == running && previous.home == home {
            return ExpectationPlan::Extend(to);
        }
    }
    ExpectationPlan::Push(ExpectationInput {
        span: Range { from, to },
        running,
        home,
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Accrual {
    pub disk_seconds: u64,
    pub run_seconds: u64,
    pub cpu_millis: u32,
    pub memory_mib: u32,
    pub disk_gib: u32,
    pub seconds: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(amounts =>
    ensures accrual_input_rule(allocation, seconds, amounts),
))]
pub fn accrual_input(allocation: &Allocation, seconds: u64) -> Accrual {
    Accrual {
        disk_seconds: if allocation.disk_gib > 0 { seconds } else { 0 },
        run_seconds: if allocation.running { seconds } else { 0 },
        cpu_millis: allocation.cpu_millis,
        memory_mib: allocation.memory_mib,
        disk_gib: allocation.disk_gib,
        seconds,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(ensures
    prepend_projection_rule(*old(target), prepared, *final(target)),
))]
pub fn prepend_projection(target: &mut Option<Continuity>, prepared: Option<Continuity>) {
    if let (Some(mut continuity), Some(prepared)) = (*target, prepared) {
        continuity.prepend(prepared);
        *target = Some(continuity);
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ProjectionMerge {
    pub complete: bool,
    pub withhold_to: Option<u64>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures merge_projection_rule(
        *old(left), right, left_complete, right_complete, *final(left), plan,
    ),
))]
pub fn merge_projection(
    left: &mut Option<Continuity>,
    right: Option<Continuity>,
    left_complete: bool,
    right_complete: bool,
) -> ProjectionMerge {
    match (*left, right) {
        (Some(mut continuity), Some(right)) => {
            let decision = continuity.merge_slice(right, left_complete, right_complete);
            *left = Some(continuity);
            ProjectionMerge {
                complete: decision.complete,
                withhold_to: if decision.keep_tail {
                    None
                } else {
                    Some(right.to)
                },
            }
        }
        (None, Some(first)) => {
            *left = Some(first);
            ProjectionMerge {
                complete: left_complete,
                withhold_to: None,
            }
        }
        (_, None) => ProjectionMerge {
            complete: false,
            withhold_to: None,
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum TruncateExpectation {
    Remove,
    Clip(u64),
    Done,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures truncate_expectation_rule(last, from, plan),
))]
pub fn truncate_expectation(last: Option<Range>, from: u64) -> TruncateExpectation {
    match last {
        Some(last) if last.from >= from => TruncateExpectation::Remove,
        Some(last) => TruncateExpectation::Clip(last.to.min(from)),
        None => TruncateExpectation::Done,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CoverageCounters {
    pub complete: bool,
    pub projected: u64,
    pub unknown: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CoverageTotals {
    pub complete: bool,
    pub projected: Option<u64>,
    pub unknown: Option<u64>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(totals =>
    ensures coverage_totals_rule(left, right, totals),
))]
pub fn allocation_coverage_totals(
    left: CoverageCounters,
    right: CoverageCounters,
) -> CoverageTotals {
    CoverageTotals {
        complete: left.complete && right.complete,
        projected: left.projected.checked_add(right.projected),
        unknown: left.unknown.checked_add(right.unknown),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WithheldTail {
    NoFallback,
    CutAt(u64),
    CutUnderflow,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures withheld_tail_rule(fallback_present, to, projected, plan),
))]
pub fn withheld_tail(fallback_present: bool, to: u64, projected: u64) -> WithheldTail {
    if !fallback_present {
        return WithheldTail::NoFallback;
    }
    match to.checked_sub(projected) {
        Some(from) => WithheldTail::CutAt(from),
        None => WithheldTail::CutUnderflow,
    }
}

//! Read-only projection from immutable allocated ledger intervals.
use super::{AllocatedPeriod, Range};
use crate::sandbox_usage::{Allocation, SandboxUsage, UsageEvent, UsageEventKind};
use serde::{Deserialize, Serialize};

mod midnight;
mod revision_chain;
pub use midnight::Continuity;
use midnight::{start_event, tail_anchored, RevisionEdge};
#[cfg(test)]
mod tests;
use revision_chain::RevisionChain;

/// Version of the allocated ledger calculation used in reusable report results.
pub const PROJECTION_VERSION: i32 = 3;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Expectation {
    pub from: u64,
    pub to: u64,
    pub running: Option<bool>,
    pub home: Option<bool>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Projection {
    pub period: AllocatedPeriod,
    pub expectations: Vec<Expectation>,
    #[serde(skip)]
    pub continuity: Option<Continuity>,
    #[serde(skip)]
    pub without_tail: Option<AllocatedPeriod>,
}

pub fn period(state: &SandboxUsage, events: &[UsageEvent], range: Range) -> AllocatedPeriod {
    project(state, events, range).period
}
pub fn project(state: &SandboxUsage, events: &[UsageEvent], range: Range) -> Projection {
    let mut continuity = Continuity {
        boundary: range.from,
        from: range.from,
        to: range.to,
        ..Default::default()
    };
    let range = Range {
        from: range.from.max(state.created_at),
        to: range.to,
    };
    let mut out = AllocatedPeriod {
        complete: true,
        ..Default::default()
    };
    let mut expectations = Vec::new();
    let mut end = range.from;
    let mut revisions = RevisionChain::new();
    for event in events {
        let edge = RevisionEdge {
            revision: event.revision,
            start: event.started_at,
            end: event.ended_at,
        };
        let owned = event.sandbox_id == state.sandbox_id && event.owner == state.owner;
        if edge.start == continuity.boundary && edge.end == continuity.boundary {
            if start_event(
                continuity.boundary,
                range.to,
                state.created_at,
                edge.start,
                edge.end,
            ) {
                if owned {
                    continuity.at_start.push(edge);
                } else {
                    continuity.at_start.broken = true;
                }
            }
            continue;
        }
        if !owned {
            out.complete = false;
            continue;
        }
        let clipped = Range {
            from: event.started_at,
            to: event.ended_at,
        }
        .intersect(range);
        let seconds = clipped.seconds();
        if seconds > 0 && (clipped.from < end || event.kind == UsageEventKind::Baseline) {
            out.complete = false;
            continue;
        }
        if range.from < range.to
            && edge.start <= edge.end
            && range.from < edge.end
            && edge.start < range.to
        {
            continuity.observed.push(edge);
        }
        revisions = revisions.observe(
            range.from,
            range.to,
            event.started_at,
            event.ended_at,
            event.revision,
        );
        if seconds == 0 {
            continue;
        }
        out.unknown_seconds += clipped.from.saturating_sub(end);
        expect(&mut expectations, end, clipped.from, None);
        expect(
            &mut expectations,
            clipped.from,
            clipped.to,
            Some(&event.allocation),
        );
        accrue(&mut out, &event.allocation, seconds);
        end = clipped.to;
    }
    let mut without_tail = None;
    let tail = Range {
        from: state.last_observed_at,
        to: range.to,
    }
    .intersect(range);
    if tail.seconds() > 0 && tail.from >= end && revisions.last.is_none_or(|r| r == state.revision)
    {
        let mut fallback = out.clone();
        fallback.unknown_seconds += range.to.saturating_sub(end);
        fallback.complete = false;
        without_tail = Some(fallback);
        continuity.tail_revision = Some(state.revision);
        let allocation = state.current_allocation();
        out.unknown_seconds += tail.from.saturating_sub(end);
        expect(&mut expectations, end, tail.from, None);
        expect(&mut expectations, tail.from, tail.to, Some(&allocation));
        accrue(&mut out, &allocation, tail.seconds());
        out.projected_tail_seconds = tail.seconds();
        end = tail.to;
    }
    out.unknown_seconds += range.to.saturating_sub(end);
    out.complete &= revisions.complete(out.unknown_seconds)
        && (range.from >= state.tracking_started_at || state.complete_lifecycle);
    expect(&mut expectations, end, range.to, None);
    continuity.with_start = continuity.at_start;
    continuity.with_start.append(continuity.observed, None);
    Projection {
        period: out,
        expectations,
        continuity: Some(continuity),
        without_tail,
    }
}

impl Projection {
    /// Reuse the retained exact-start checkpoints before the new projection.
    pub fn prepend_boundary(&mut self, prepared: &Self) {
        let (Some(projected), Some(prepared)) = (&mut self.continuity, prepared.continuity) else {
            return;
        };
        if projected.boundary == prepared.boundary {
            let mut combined = prepared.at_start;
            combined.append(projected.at_start, None);
            projected.at_start = combined;
            combined.append(projected.observed, None);
            projected.with_start = combined;
        }
    }

    /// Fold one report slice without changing the allocation arithmetic order.
    pub fn merge_into(
        mut self,
        period: &mut AllocatedPeriod,
        continuity: &mut Option<Continuity>,
        expectations: &mut Vec<Expectation>,
    ) {
        match (continuity.as_mut(), self.continuity) {
            (Some(left), Some(right)) => {
                period.complete &= left.join(right);
                if right
                    .tail_revision
                    .is_some_and(|revision| !tail_anchored(left.observed.last, revision))
                {
                    self.withhold_tail(right.to);
                }
            }
            (None, Some(first)) => *continuity = Some(first),
            (_, None) => period.complete = false,
        }
        period.merge(&self.period);
        expectations.extend(self.expectations);
    }

    fn withhold_tail(&mut self, to: u64) {
        let Some(period) = self.without_tail.take() else {
            self.period.complete = false;
            return;
        };
        let from = to - self.period.projected_tail_seconds;
        self.period = period;
        while self
            .expectations
            .last()
            .is_some_and(|last| last.from >= from)
        {
            self.expectations.pop();
        }
        if let Some(last) = self.expectations.last_mut() {
            last.to = last.to.min(from);
        }
        expect(&mut self.expectations, from, to, None);
    }
}

fn expect(out: &mut Vec<Expectation>, from: u64, to: u64, allocation: Option<&Allocation>) {
    if from >= to {
        return;
    }
    let running = allocation.map(|a| a.running);
    let home = allocation.map(|a| a.disk_gib > 0);
    if let Some(last) = out.last_mut() {
        if last.to == from && last.running == running && last.home == home {
            last.to = to;
            return;
        }
    }
    out.push(Expectation {
        from,
        to,
        running,
        home,
    });
}
pub fn accrue(out: &mut AllocatedPeriod, allocation: &Allocation, seconds: u64) {
    out.disk_retained_seconds += if allocation.disk_gib > 0 {
        seconds as f64
    } else {
        0.0
    };
    out.uptime_seconds += if allocation.running {
        seconds as f64
    } else {
        0.0
    };
    out.cpu_core_hours += allocation.cpu_millis as f64 * seconds as f64 / 3_600_000.0;
    out.memory_gib_hours += allocation.memory_mib as f64 * seconds as f64 / 3_686_400.0;
    out.disk_gib_hours += allocation.disk_gib as f64 * seconds as f64 / 3600.0;
}

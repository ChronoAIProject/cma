//! Read-only projection from immutable allocated ledger intervals.
use super::{AllocatedPeriod, Range};
use crate::sandbox_usage::{Allocation, SandboxUsage, UsageEvent};
use serde::{Deserialize, Serialize};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

pub(crate) mod midnight;
pub(crate) mod revision_chain;
pub use midnight::Continuity;
use projection_rules::{
    account_event, account_tail, accrual_input, complete_projection, expectation_plan,
    merge_projection, prepend_projection, projection_window, truncate_expectation, withheld_tail,
    EventAccounting, ExpectationInput, ExpectationPlan, TruncateExpectation, WithheldTail,
};
pub(crate) mod projection_rules;
#[cfg(test)]
mod tests;
use revision_chain::RevisionChain;

/// Version of the allocated ledger calculation used in reusable report results.
#[cfg_attr(verus_keep_ghost, verus_verify)]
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

// formal: core — Select the allocation period returned by the same projection. | sandbox_metrics::allocation::projection_rules::account_event
pub fn period(state: &SandboxUsage, events: &[UsageEvent], range: Range) -> AllocatedPeriod {
    project(state, events, range).period
}
// formal: core — Apply the proved event and tail choices in original ledger order. | sandbox_metrics::allocation::projection_rules::account_event
pub fn project(state: &SandboxUsage, events: &[UsageEvent], range: Range) -> Projection {
    let mut continuity = Continuity {
        boundary: range.from,
        from: range.from,
        to: range.to,
        ..Default::default()
    };
    let range = projection_window(range, state.created_at);
    let mut out = AllocatedPeriod {
        complete: true,
        ..Default::default()
    };
    let mut expectations = Vec::new();
    let mut end = range.from;
    let mut revisions = RevisionChain::new();
    for event in events {
        let (clipped, seconds, gap) =
            match account_event(&mut continuity, &mut revisions, state, event, range, end) {
                EventAccounting::Rejected => {
                    out.complete = false;
                    continue;
                }
                EventAccounting::Empty => continue,
                EventAccounting::Accrue { span, seconds, gap } => (span, seconds, gap),
            };
        out.unknown_seconds += gap;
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
    if let Some(tail) = account_tail(state, range, end, revisions) {
        let mut fallback = out.clone();
        fallback.unknown_seconds += tail.fallback_gap;
        fallback.complete = false;
        without_tail = Some(fallback);
        continuity.tail_revision = Some(state.revision);
        let allocation = state.current_allocation();
        out.unknown_seconds += tail.gap;
        expect(&mut expectations, end, tail.span.from, None);
        expect(
            &mut expectations,
            tail.span.from,
            tail.span.to,
            Some(&allocation),
        );
        accrue(&mut out, &allocation, tail.seconds);
        out.projected_tail_seconds = tail.seconds;
        end = tail.span.to;
    }
    out.unknown_seconds += range.to.saturating_sub(end);
    out.complete = complete_projection(
        out.complete,
        revisions,
        out.unknown_seconds,
        range.from,
        state.tracking_started_at,
        state.complete_lifecycle,
    );
    expect(&mut expectations, end, range.to, None);
    continuity.finish();
    Projection {
        period: out,
        expectations,
        continuity: Some(continuity),
        without_tail,
    }
}

impl Projection {
    /// Reuse the retained exact-start checkpoints before the new projection.
    // formal: core — Apply the retained boundary rule to the actual optional continuity records. | sandbox_metrics::allocation::projection_rules::prepend_projection
    pub fn prepend_boundary(&mut self, prepared: &Self) {
        prepend_projection(&mut self.continuity, prepared.continuity);
    }

    /// Fold one report slice without changing the allocation arithmetic order.
    // formal: core — Apply the continuity merge and retained-tail decision before adding the slice. | sandbox_metrics::allocation::projection_rules::merge_projection
    pub fn merge_into(
        mut self,
        period: &mut AllocatedPeriod,
        continuity: &mut Option<Continuity>,
        expectations: &mut Vec<Expectation>,
    ) {
        let decision = merge_projection(
            continuity,
            self.continuity,
            period.complete,
            self.period.complete,
        );
        period.complete = decision.complete;
        if let Some(to) = decision.withhold_to {
            self.withhold_tail(to);
        }
        period.merge(&self.period);
        expectations.extend(self.expectations);
    }

    // formal: core — Apply the proved expectation suffix decision to the existing fallback. | sandbox_metrics::allocation::projection_rules::withheld_tail
    fn withhold_tail(&mut self, to: u64) {
        let fallback = self.without_tail.take();
        let projected = self.period.projected_tail_seconds;
        let from = match withheld_tail(fallback.is_some(), to, projected) {
            WithheldTail::NoFallback => {
                self.period.complete = false;
                return;
            }
            WithheldTail::CutAt(from) => from,
            WithheldTail::CutUnderflow => to - projected,
        };
        let Some(period) = fallback else {
            unreachable!("a projected tail cutoff requires its fallback");
        };
        self.period = period;
        while let Some(last) = self.expectations.last_mut() {
            match truncate_expectation(
                Some(Range {
                    from: last.from,
                    to: last.to,
                }),
                from,
            ) {
                TruncateExpectation::Remove => {
                    self.expectations.pop();
                }
                TruncateExpectation::Clip(to) => {
                    last.to = to;
                    break;
                }
                TruncateExpectation::Done => break,
            }
        }
        expect(&mut self.expectations, from, to, None);
    }
}

// formal: core — Apply the proved coalescing action to the actual last interval. | sandbox_metrics::allocation::projection_rules::expectation_plan
fn expect(out: &mut Vec<Expectation>, from: u64, to: u64, allocation: Option<&Allocation>) {
    let last = out.last_mut();
    let previous = last.as_ref().map(|last| ExpectationInput {
        span: Range {
            from: last.from,
            to: last.to,
        },
        running: last.running,
        home: last.home,
    });
    match (expectation_plan(previous, from, to, allocation), last) {
        (ExpectationPlan::Keep, _) => (),
        (ExpectationPlan::Extend(to), Some(last)) => last.to = to,
        (ExpectationPlan::Push(next), _) => out.push(Expectation {
            from: next.span.from,
            to: next.span.to,
            running: next.running,
            home: next.home,
        }),
        (ExpectationPlan::Extend(_), None) => unreachable!("extend requires a preceding interval"),
    }
}
// formal: core — Apply the integer accrual input plan before the existing floating-point operations. | sandbox_metrics::allocation::projection_rules::accrual_input
pub fn accrue(out: &mut AllocatedPeriod, allocation: &Allocation, seconds: u64) {
    let amounts = accrual_input(allocation, seconds);
    out.disk_retained_seconds += amounts.disk_seconds as f64;
    out.uptime_seconds += amounts.run_seconds as f64;
    out.cpu_core_hours += amounts.cpu_millis as f64 * amounts.seconds as f64 / 3_600_000.0;
    out.memory_gib_hours += amounts.memory_mib as f64 * amounts.seconds as f64 / 3_686_400.0;
    out.disk_gib_hours += amounts.disk_gib as f64 * amounts.seconds as f64 / 3600.0;
}

verus! {

pub open spec fn projection_window_rule(requested: Range, created_at: u64, window: Range) -> bool {
    window.to == requested.to
        && window.from >= requested.from && window.from >= created_at
        && (window.from == requested.from || window.from == created_at)
}

pub open spec fn event_accounting_rule(
    before: Continuity,
    prior: RevisionChain,
    state: &SandboxUsage,
    event: &UsageEvent,
    window: Range,
    end: u64,
    after: Continuity,
    revisions: RevisionChain,
    action: EventAccounting,
) -> bool {
    let edge = RevisionEdge { revision: event.revision, start: event.started_at, end: event.ended_at };
    let owns_event = state.sandbox_id.0@ == event.sandbox_id.0@ && state.owner.0@ == event.owner.0@;
    let scope_valid = !(action is Rejected);
    let start = vstd::math::max(window.from as int, edge.start as int);
    let finish = vstd::math::min(window.to as int, edge.end as int);
    &&& super::midnight::observed_edge_ownership(
        before, state.created_at, edge, owns_event, end, event.kind, after, scope_valid,
    )
    &&& if scope_valid {
        super::revision_chain::observed_revision(prior, window.from, window.to,
            edge.start, edge.end, edge.revision, revisions)
    } else {
        revisions == prior
    }
    &&& match action {
        EventAccounting::Rejected => true,
        EventAccounting::Empty => finish <= start,
        EventAccounting::Accrue { span, seconds, gap } => finish > start && span.from == start
            && span.to == finish && seconds as int == finish - start
            && gap as int == vstd::math::max(0, start - end),
    }
}

pub open spec fn tail_accounting_rule(
    state: &SandboxUsage, requested: Range, end: u64, revisions: RevisionChain,
    plan: Option<TailAccounting>,
) -> bool {
    let anchored = revisions.last.is_none() || revisions.last == Some(state.revision);
    let start = vstd::math::max(state.last_observed_at as int, requested.from as int);
    let usable = anchored && end <= start < requested.to;
    match plan {
        None => !usable,
        Some(plan) => usable && plan.span.from == start && plan.span.to == requested.to
            && plan.seconds as int == requested.to - start
            && plan.gap as int == start - end
            && plan.fallback_gap as int == requested.to as int - end,
    }
}

pub open spec fn completed_projection_rule(
    accepted: bool, revisions: RevisionChain, unknown: u64, start: u64,
    tracking_started: u64, lifecycle_complete: bool, complete: bool,
) -> bool {
    complete <==> accepted && revisions.contiguous && unknown == 0
        && (lifecycle_complete || start >= tracking_started)
}

pub open spec fn expectation_plan_rule(
    previous: Option<ExpectationInput>, from: u64, to: u64,
    allocation: Option<&Allocation>, plan: ExpectationPlan,
) -> bool {
    let running = match allocation { Some(a) => Some(a.running), None => None };
    let home = match allocation { Some(a) => Some(a.disk_gib != 0), None => None };
    let contiguous = previous matches Some(prior)
        && prior.span.to == from && (prior.running, prior.home) == (running, home);
    match plan {
        ExpectationPlan::Keep => to <= from,
        ExpectationPlan::Extend(end) => from < to && contiguous && end == to,
        ExpectationPlan::Push(next) => from < to && !contiguous
            && next.span == (Range { from, to }) && (next.running, next.home) == (running, home),
    }
}

pub open spec fn accrual_input_rule(allocation: &Allocation, seconds: u64, amounts: Accrual) -> bool {
    &&& amounts.disk_seconds == if allocation.disk_gib == 0 { 0 } else { seconds }
    &&& amounts.run_seconds == if allocation.running { seconds } else { 0 }
    &&& amounts.cpu_millis == allocation.cpu_millis
    &&& amounts.memory_mib == allocation.memory_mib
    &&& amounts.disk_gib == allocation.disk_gib
    &&& amounts.seconds == seconds
}


pub open spec fn prepend_projection_rule(
    before: Option<Continuity>, prepared: Option<Continuity>, after: Option<Continuity>,
) -> bool {
    match (before, prepared) {
        (Some(before), Some(prepared)) => after matches Some(after)
            && super::midnight::prepended_evidence(before, prepared, after),
        _ => after == before,
    }
}

pub open spec fn merge_projection_rule(
    before: Option<Continuity>, right: Option<Continuity>, left_complete: bool,
    right_complete: bool, after: Option<Continuity>, plan: ProjectionMerge,
) -> bool {
    match (before, right) {
        (Some(before), Some(right)) => after matches Some(after)
            && {
                let keep = right.tail_revision.is_none()
                    || super::midnight::tail_anchor_rule(after.observed.last, right.tail_revision.unwrap(), true);
                super::midnight::merged_slice(before, right, left_complete, right_complete, after,
                    super::midnight::CoverageDecision { complete: plan.complete, keep_tail: keep })
                    && plan.withhold_to == if keep { None } else { Some(right.to) }
            },
        (None, Some(right)) => after == Some(right) && plan.complete == left_complete && plan.withhold_to.is_none(),
        (_, None) => after == before && !plan.complete && plan.withhold_to.is_none(),
    }
}

pub open spec fn truncate_expectation_rule(
    last: Option<Range>, from: u64, plan: TruncateExpectation,
) -> bool {
    match plan {
        TruncateExpectation::Done => last.is_none(),
        TruncateExpectation::Remove => last matches Some(last) && from <= last.from,
        TruncateExpectation::Clip(end) => last matches Some(last) && last.from < from
            && end <= from && end <= last.to && (end == from || end == last.to),
    }
}


pub open spec fn coverage_totals_rule(
    left: CoverageCounters, right: CoverageCounters, totals: CoverageTotals,
) -> bool {
    let projected = left.projected as int + right.projected;
    let unknown = left.unknown as int + right.unknown;
    &&& totals.complete == (left.complete && right.complete)
    &&& (totals.projected.is_none() <==> projected > u64::MAX)
    &&& (totals.projected matches Some(total) ==> total == projected)
    &&& (totals.unknown.is_none() <==> unknown > u64::MAX)
    &&& (totals.unknown matches Some(total) ==> total == unknown)
}


pub open spec fn withheld_tail_rule(
    fallback_present: bool, to: u64, projected: u64, plan: WithheldTail,
) -> bool {
    match plan {
        WithheldTail::NoFallback => !fallback_present,
        WithheldTail::CutAt(from) => fallback_present && from as int + projected == to,
        WithheldTail::CutUnderflow => fallback_present && projected > to,
    }
}

}

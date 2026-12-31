use cma_types::{SandboxId, SubjectId};
use cma_usage::allocation_midnight::{Continuity, RevisionEdge, RevisionSpan};
use cma_usage::sandbox_usage::{Allocation, SandboxUsage, UsageEvent, UsageTotals};
use cma_usage::{allocation_projection_proofs::*, Range, RevisionChain};
use vstd::prelude::*;

verus! {

fn read_clipped_window() {
    let asked = Range { from: 10, to: 20 };
    let later = projection_window(asked, 15);
    assert(later.from == 15 && later.to == 20); // checks projection_window_rule as allocation_project_window with projection_client::read_clipped_window in allocation_bucket_coverage::retained_rollup_binds_exact_interval_and_live_source
    let before = projection_window(asked, 5);
    assert(before.from == 10 && before.to == 20);
}

fn original_state(owner: String) -> (state: SandboxUsage)
    ensures
        state.owner.0 == owner, state.sandbox_id.0@ == "sandbox"@,
        state.created_at == 0, state.revision == 7, state.last_observed_at == 20,
{
    SandboxUsage {
        sandbox_id: SandboxId("sandbox".to_owned()), owner: SubjectId(owner),
        name: String::new(), status: "active".to_owned(),
        allocation: Allocation { running: true, cpu_millis: 3, memory_mib: 12, disk_gib: 2 },
        created_at: 0, tracking_started_at: 0, last_observed_at: 20,
        source_seq: 7, source_revision: 7, revision: 7, has_started: true,
        complete_lifecycle: true,
        totals: UsageTotals {
            uptime_seconds: 0, cpu_millis_seconds: 0, memory_mib_seconds: 0, disk_gib_seconds: 0,
        },
    }
}

fn empty_evidence() -> (evidence: Continuity)
    ensures evidence.boundary == 10, evidence.from == 10, evidence.to == 30,
        evidence.observed.last.is_none(), !evidence.observed.broken,
        evidence.at_start.last.is_none(), !evidence.at_start.broken,
        evidence.observed.first.is_none(), evidence.at_start.first.is_none(),
        evidence.with_start.first.is_none(), evidence.with_start.last.is_none(),
        !evidence.with_start.broken, evidence.tail_revision.is_none(),
{
    let span = RevisionSpan { first: None, last: None, broken: false };
    Continuity {
        boundary: 10, from: 10, to: 30, observed: span, with_start: span, at_start: span,
        tail_revision: None,
    }
}

fn observe_a_zero_duration_revision(
    matching: &UsageEvent,
    foreign: &UsageEvent,
)
    requires
        matching.owner.0@ == "owner"@, foreign.owner.0@ == "foreign"@,
        matching.sandbox_id.0@ == "sandbox"@, foreign.sandbox_id.0@ == "sandbox"@,
        matching.started_at == 20, matching.ended_at == 20, matching.revision == 7,
        foreign.started_at == 20, foreign.ended_at == 20, foreign.revision == 7,
{
    let state = original_state("owner".to_owned());
    let mut observed = empty_evidence();
    let mut chain = RevisionChain { last: Some(6), contiguous: true };
    let bounds = Range { from: 10, to: 30 };
    let refused = account_event(&mut observed, &mut chain, &state, foreign, bounds, 20);
    assert(refused is Rejected && chain.last == Some(6));
    let zero = account_event(&mut observed, &mut chain, &state, matching, bounds, 20);
    assert(zero is Empty && chain.last == Some(7) && chain.contiguous); // checks event_accounting_rule as allocation_project_event with projection_client::observe_a_zero_duration_revision in allocation_bucket_coverage::retained_rollup_binds_exact_interval_and_live_source
}

fn requires_the_revision_anchor_for_tail() {
    let state = original_state("owner".to_owned());
    let bounds = Range { from: 10, to: 30 };
    let same = RevisionChain { last: Some(7), contiguous: true };
    let stale = RevisionChain { last: Some(6), contiguous: true };
    let tail = account_tail(&state, bounds, 20, same);
    let rejected = account_tail(&state, bounds, 20, stale);
    assert(rejected.is_none()); // checks tail_accounting_rule as allocation_project_tail with projection_client::requires_the_revision_anchor_for_tail in allocation_bucket_coverage::retained_rollup_rejects_projected_tail_at_the_wrong_head
    assert(tail matches Some(tail) && tail.span.from == 20 && tail.span.to == 30 && tail.seconds == 10);
    let overlapping = account_tail(&state, bounds, 21, same);
    assert(overlapping.is_none());
}

fn completeness_needs_observed_seconds_and_a_chain() {
    let chain = RevisionChain { last: Some(7), contiguous: true };
    let known = complete_projection(true, chain, 0, 10, 10, false);
    let unknown = complete_projection(true, chain, 1, 10, 10, false);
    let early = complete_projection(true, chain, 0, 9, 10, false);
    assert(known && !unknown && !early); // checks completed_projection_rule as allocation_project_complete with projection_client::completeness_needs_observed_seconds_and_a_chain in allocation_bucket_coverage::retained_rollup_binds_exact_interval_and_live_source
}

fn extends_only_a_contiguous_matching_expectation() {
    let allocation = Allocation { running: false, cpu_millis: 0, memory_mib: 0, disk_gib: 10 };
    let existing = ExpectationInput { span: Range { from: 5, to: 10 }, running: Some(false), home: Some(true) };
    let extend = expectation_plan(Some(existing), 10, 20, Some(&allocation));
    assert(extend matches ExpectationPlan::Extend(to) && to == 20); // checks expectation_plan_rule as allocation_project_expect with projection_client::extends_only_a_contiguous_matching_expectation in allocation_bucket_coverage::retained_rollup_rejects_projected_tail_at_the_wrong_head
    let gap = expectation_plan(Some(existing), 12, 20, Some(&allocation));
    assert(gap matches ExpectationPlan::Push(next) && next.span.from == 12
        && next.span.to == 20 && next.running == Some(false) && next.home == Some(true));
    let empty = expectation_plan(None, 10, 10, None);
    assert(empty is Keep);
}

fn accrues_retained_home_independently_of_running() {
    let paused = Allocation { running: false, cpu_millis: 0, memory_mib: 0, disk_gib: 10 };
    let amounts = accrual_input(&paused, 60);
    assert(amounts.disk_seconds == 60 && amounts.run_seconds == 0); // checks accrual_input_rule as allocation_project_accrue with projection_client::accrues_retained_home_independently_of_running in allocation_bucket_coverage::retained_rollup_rejects_projected_tail_at_the_wrong_head
    assert(amounts.disk_gib == 10 && amounts.cpu_millis == 0 && amounts.memory_mib == 0 && amounts.seconds == 60);
    let running = Allocation { running: true, cpu_millis: 3, memory_mib: 2, disk_gib: 0 };
    let amounts = accrual_input(&running, 60);
    assert(amounts.disk_seconds == 0 && amounts.run_seconds == 60 && amounts.cpu_millis == 3);
}

fn truncates_only_the_excluded_tail() {
    let outside = truncate_expectation(Some(Range { from: 20, to: 30 }), 20);
    let cross = truncate_expectation(Some(Range { from: 15, to: 30 }), 20);
    assert(outside is Remove && (cross matches TruncateExpectation::Clip(end) && end == 20)); // checks truncate_expectation_rule as allocation_project_truncate with projection_client::truncates_only_the_excluded_tail in sandbox_metrics::allocation::tests::midnight_split_cannot_use_an_empty_slice_to_bypass_the_tail_revision
    let empty = truncate_expectation(None, 20);
    let prior = truncate_expectation(Some(Range { from: 10, to: 15 }), 20);
    assert(empty is Done && (prior matches TruncateExpectation::Clip(end) && end == 15));
}


fn prepends_only_a_matching_boundary() {
    let edge = RevisionEdge { revision: 4, start: 10, end: 10 };
    let span = RevisionSpan { first: Some(edge), last: Some(edge), broken: false };
    let base = empty_evidence();
    let mut projected = Some(base);
    let prepared = Continuity { at_start: span, ..base };
    prepend_projection(&mut projected, Some(prepared));
    assert(projected matches Some(done) && done.at_start.last == Some(edge)); // checks prepend_projection_rule as allocation_project_prepend with projection_client::prepends_only_a_matching_boundary in sandbox_metrics::allocation::tests::midnight_split_preserves_strict_outer_edges_gaps_and_a_spanning_revision
    let mut missing = None;
    prepend_projection(&mut missing, Some(prepared));
    assert(missing.is_none());
}

fn merge_withholds_a_tail_without_a_matching_revision() {
    let old = RevisionEdge { revision: 5, start: 0, end: 10 };
    let prior = RevisionSpan { first: Some(old), last: Some(old), broken: false };
    let mut left = Some(Continuity {
        boundary: 0, from: 0, to: 10, observed: prior, with_start: prior,
        at_start: RevisionSpan { first: None, last: None, broken: false }, tail_revision: None,
    });
    let right = empty_evidence();
    let unanchored = Continuity { tail_revision: Some(7), ..right };
    let decision = merge_projection(&mut left, Some(unanchored), true, true);
    assert(!decision.complete && decision.withhold_to == Some(30)); // checks merge_projection_rule as allocation_project_merge with projection_client::merge_withholds_a_tail_without_a_matching_revision in sandbox_metrics::allocation::tests::midnight_split_cannot_use_an_empty_slice_to_bypass_the_tail_revision
    assert(left matches Some(left) && left.to == 30);
    let mut first = None;
    let seed = merge_projection(&mut first, Some(unanchored), true, false);
    assert(seed.complete && seed.withhold_to.is_none() && first.is_some());
}

fn preserves_independent_coverage_totals() {
    let before = CoverageCounters { complete: true, projected: 10, unknown: 1 };
    let next = CoverageCounters { complete: false, projected: 5, unknown: 20 };
    let totals = allocation_coverage_totals(before, next);
    assert(!totals.complete && totals.projected == Some(15) && totals.unknown == Some(21)); // checks coverage_totals_rule as allocation_project_totals with projection_client::preserves_independent_coverage_totals in sandbox_metrics::allocation::tests::midnight_split_cannot_use_an_empty_slice_to_bypass_the_tail_revision
    let overflow = allocation_coverage_totals(
        CoverageCounters { complete: true, projected: u64::MAX, unknown: 0 },
        CoverageCounters { complete: true, projected: 1, unknown: 1 },
    );
    assert(overflow.complete && overflow.projected.is_none() && overflow.unknown == Some(1));
}


fn only_an_existing_fallback_can_withhold_the_tail() {
    let absent = withheld_tail(false, 30, 20);
    let retained = withheld_tail(true, 30, 20);
    assert(absent is NoFallback && (retained matches WithheldTail::CutAt(from) && from == 10)); // checks withheld_tail_rule as allocation_project_withhold with projection_client::only_an_existing_fallback_can_withhold_the_tail in sandbox_metrics::allocation::tests::midnight_split_cannot_use_an_empty_slice_to_bypass_the_tail_revision
    let invalid = withheld_tail(true, 30, 31);
    assert(invalid is CutUnderflow);
}

}

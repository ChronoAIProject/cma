use cma_types::{SandboxId, SubjectId};
use cma_usage::allocation_midnight::{Continuity, RevisionSpan};
use cma_usage::sandbox_metrics::MetricsError;
use cma_usage::sandbox_usage::{Allocation, SandboxUsage, UsageTotals};
use cma_usage::{retained_rollup_proofs::*, Range};
use vstd::prelude::*;

verus! {

fn state(owner: String, name: String, revision: u64) -> (out: SandboxUsage)
    ensures out.owner.0 == owner, out.name == name, out.revision == revision,
        out.sandbox_id.0@ == "sb"@, out.created_at == 0,
        out.status@ == "active"@,
{
    SandboxUsage {
        sandbox_id: SandboxId("sb".to_owned()), owner: SubjectId(owner), name,
        status: "active".to_owned(),
        allocation: Allocation { running: true, cpu_millis: 3, memory_mib: 10, disk_gib: 5 },
        created_at: 0, tracking_started_at: 0, last_observed_at: 60,
        source_seq: revision, source_revision: revision, revision,
        has_started: true, complete_lifecycle: true,
        totals: UsageTotals {
            uptime_seconds: 0, cpu_millis_seconds: 0, memory_mib_seconds: 0, disk_gib_seconds: 0,
        },
    }
}

fn current_source<'a>(owner: &'a str, tail: u64) -> (row: RollupSource<'a>)
    ensures row.owner@ == owner@, row.sandbox_id@ == "sb"@,
        row.version == 3, row.day == 0, row.watermark == 5, row.tail == tail,
        row.interval.from == 0, row.interval.to == 60,
        row.continuity.is_some(), row.start_closed, row.complete,
{
    let span = RevisionSpan { first: None, last: None, broken: false };
    RollupSource {
        version: 3, sandbox_id: "sb", owner, day: 0, watermark: 5,
        interval: Range { from: 0, to: 60 },
        continuity: Some(Continuity {
            boundary: 0, from: 0, to: 60, observed: span,
            with_start: span, at_start: span, tail_revision: Some(5),
        }),
        tail, start_closed: true, complete: true,
    }
}

fn refuses_a_projected_tail_from_a_newer_revision() {
    let now = state("owner".to_owned(), "first".to_owned(), 6);
    let range = Range { from: 0, to: 60 };
    let tailed = current_source("owner", 1);
    let reused = valid_rollup_source(&now, range, 0, &tailed);
    assert(!reused); // checks rollup_source_rule as rollup_source with rollup_client::refuses_a_projected_tail_from_a_newer_revision in allocation_bucket_coverage::retained_rollup_rejects_projected_tail_at_the_wrong_head
    let closed = current_source("owner", 0);
    let accepted = valid_rollup_source(&now, range, 0, &closed);
    assert(accepted);
    let foreign = current_source("foreign", 0);
    let refused = valid_rollup_source(&now, range, 0, &foreign);
    assert(!refused);
}

fn floors_a_nonzero_utc_day() {
    let before = rollup_day(172_799);
    assert(before == 86_400); // checks utc_rollup_day as rollup_day with rollup_client::floors_a_nonzero_utc_day in allocation_bucket_coverage::retained_rollup_binds_exact_interval_and_live_source
    let next = rollup_day(172_800);
    assert(next == 172_800);
}

fn permits_last_exact_rollup_read_limit() {
    let day = Range { from: 86_400, to: 172_800 };
    let limit = checked_rollup_day(200, day);
    assert(limit == Ok(86_400)); // checks rollup_read_range_rule as rollup_read with rollup_client::permits_last_exact_rollup_read_limit in allocation_bucket_coverage::retained_rollup_binds_exact_interval_and_live_source
    let excess = checked_rollup_day(201, day);
    assert(excess == Err(MetricsError::Busy));
    let extra_second = checked_rollup_day(200, Range { from: 86_400, to: 172_801 });
    assert(extra_second == Err(MetricsError::Busy));
}

fn preserves_only_an_exact_requested_slice(requested: &[Range])
    requires requested@ == seq![Range { from: 10, to: 20 }, Range { from: 20, to: 30 }],
{
    let exact = Range { from: 20, to: 30 };
    let selected = requested_rollup_slice(requested, exact);
    assert(selected == Some(exact)); // checks requested_rollup_slice_rule as rollup_slice with rollup_client::preserves_only_an_exact_requested_slice in allocation_bucket_coverage::retained_rollup_binds_exact_interval_and_live_source
    let wider = requested_rollup_slice(requested, Range { from: 10, to: 30 });
    assert(wider.is_none());
}

fn picks_the_first_compatible_state_with_exact_values(owners: &[SandboxUsage])
    requires
        owners@.len() == 2,
        owners@[0].owner.0@ == "owner"@, owners@[1].owner.0@ == "owner"@,
        owners@[0].sandbox_id.0@ == "sb"@, owners@[1].sandbox_id.0@ == "sb"@,
        owners@[0].revision == 6, owners@[1].revision == 5,
{
    let row = current_source("owner", 0);
    let selected = first_rollup_source(owners, Range { from: 0, to: 60 }, 0, &row);
    assert(selected == Some(0)); // checks first_rollup_source_rule as rollup_first_source with rollup_client::picks_the_first_compatible_state_with_exact_values in allocation_bucket_coverage::retained_rollup_binds_exact_interval_and_live_source
    let foreign = current_source("other", 0);
    let rejected = first_rollup_source(owners, Range { from: 0, to: 60 }, 0, &foreign);
    assert(rejected.is_none());
}

fn reads_evidence_only_for_the_current_schema() {
    let current = rollup_evidence_field(3);
    assert(current matches Some(field) && field@ == "revision_evidence"@); // checks rollup_evidence_field_rule as rollup_evidence_field with rollup_client::reads_evidence_only_for_the_current_schema in allocation_bucket_coverage::retained_rollup_binds_exact_interval_and_live_source
    let legacy = rollup_evidence_field(2);
    assert(legacy.is_none());
}

fn preserves_the_existing_revision_encoding_and_legacy_filter() {
    let plan = rollup_publication(86_401, 86_401, u64::MAX);
    assert(plan.match_revision == -1i64 && plan.legacy_versions@ == seq![1i32, 2i32]); // checks rollup_publication_rule as rollup_publication with rollup_client::preserves_the_existing_revision_encoding_and_legacy_filter in allocation_bucket_coverage::retained_rollup_binds_exact_interval_and_live_source
    assert(plan.day == 86_400 && !plan.start_closed);
    let later = rollup_publication(86_401, 86_402, 5);
    assert(later.start_closed && later.match_revision == 5);
}

fn only_a_stored_true_closes_the_start() {
    let missing = decoded_rollup_start_closed(None);
    assert(!missing); // checks rollup_start_closed_rule as rollup_start_closed with rollup_client::only_a_stored_true_closes_the_start in allocation_bucket_coverage::retained_rollup_binds_exact_interval_and_live_source
    let set = decoded_rollup_start_closed(Some(true));
    let clear = decoded_rollup_start_closed(Some(false));
    assert(set && !clear);
}

}

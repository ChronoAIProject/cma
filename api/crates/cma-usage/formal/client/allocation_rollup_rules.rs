use cma_usage::{allocation_rollup_rules::*, sandbox_metrics::Range, sandbox_usage::Allocation};
use vstd::prelude::*;

verus! {

pub fn cache_reuse_requires_matching_authority_and_closed_newer_history() {
    let range = Range { from: 86_401, to: 89_000 };
    let live = Allocation { running: true, cpu_millis: 1_000, memory_mib: 512, disk_gib: 10 };
    let source = AllocationRollupSource {
        sandbox: "sandbox", owner: "owner", created_at: 10, revision: 12,
        status: "running", allocation: &live,
    };
    let stopped_source = AllocationRollupSource {
        sandbox: "sandbox", owner: "owner", created_at: 10, revision: 12,
        status: "retired", allocation: &live,
    };
    let foreign = AllocationRollupSource {
        sandbox: "sandbox", owner: "other", created_at: 10, revision: 12,
        status: "running", allocation: &live,
    };
    let mut retained = RetainedAllocationRollup {
        version: 3, sandbox: "sandbox", owner: "owner", day: 86_400,
        range, source_watermark: 12, tail_seconds: 1, has_continuity: true,
        start_closed: false, complete: true,
    };
    let current = allocation_rollup_authority(&source, range, &retained);
    let changed_tail = allocation_rollup_authority(&stopped_source, range, &retained);
    let wrong_owner = allocation_rollup_authority(&foreign, range, &retained);
    retained.tail_seconds = 0;
    retained.source_watermark = 11;
    let older_open = allocation_rollup_authority(&source, range, &retained);
    retained.start_closed = true;
    let older_closed = allocation_rollup_authority(&source, range, &retained);
    retained.source_watermark = 13;
    let future = allocation_rollup_authority(&source, range, &retained);
    retained.source_watermark = 12;
    retained.has_continuity = false;
    let no_evidence = allocation_rollup_authority(&source, range, &retained);
    assert(current && !changed_tail && !wrong_owner && !older_open && older_closed && !future && !no_evidence); // checks allocation_rollup_authority_rule as allocation_rollup_authority with allocation_rollup_rules::cache_reuse_requires_matching_authority_and_closed_newer_history in allocation_rollup_boundary::daily_rollup_requires_the_original_sandbox_owner_and_window
}

pub fn raw_daily_projection_stays_with_an_original_cache_miss() {
    let ids = ["sandbox-a", "sandbox-b", "sandbox-b"];
    let selected = allocation_rollup_raw_source(&ids, "sandbox-b");
    let unknown = allocation_rollup_raw_source(&ids, "sandbox-bb");
    let empty = allocation_rollup_raw_source(&[], "sandbox-b");
    assert(selected && !unknown && !empty); // checks allocation_rollup_raw_source_rule as allocation_rollup_raw_source with allocation_rollup_rules::raw_daily_projection_stays_with_an_original_cache_miss in allocation_rollup_boundary::daily_rollup_projects_only_an_exact_cache_miss
}

}

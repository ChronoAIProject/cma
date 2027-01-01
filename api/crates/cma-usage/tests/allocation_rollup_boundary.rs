use cma_usage::{
    allocation_rollup_rules::{
        allocation_rollup_authority, allocation_rollup_raw_source, AllocationRollupSource,
        RetainedAllocationRollup,
    },
    sandbox_metrics::Range,
    sandbox_usage::Allocation,
};

#[test]
fn daily_rollup_requires_the_original_sandbox_owner_and_window() {
    let range = Range {
        from: 86_401,
        to: 89_000,
    };
    let allocation = Allocation {
        running: true,
        cpu_millis: 1_000,
        memory_mib: 512,
        disk_gib: 10,
    };
    let source = AllocationRollupSource {
        sandbox: "sandbox-a",
        owner: "owner-a",
        revision: 12,
        created_at: 10,
        status: "running",
        allocation: &allocation,
    };
    let mut retained = RetainedAllocationRollup {
        version: 3,
        sandbox: "sandbox-a",
        owner: "owner-a",
        day: 86_400,
        range,
        source_watermark: 12,
        tail_seconds: 1,
        has_continuity: true,
        start_closed: false,
        complete: true,
    };
    assert!(allocation_rollup_authority(&source, range, &retained));
    retained.owner = "owner-b";
    assert!(!allocation_rollup_authority(&source, range, &retained));
    retained.owner = "owner-a";
    retained.sandbox = "sandbox-b";
    assert!(!allocation_rollup_authority(&source, range, &retained));
    retained.sandbox = "sandbox-a";
    retained.day = 86_401;
    assert!(!allocation_rollup_authority(&source, range, &retained));
    retained.day = 86_400;
    retained.range.to = 89_001;
    assert!(!allocation_rollup_authority(&source, range, &retained));
    retained.range = range;
    retained.version = 2;
    assert!(!allocation_rollup_authority(&source, range, &retained));
    retained.version = 3;
    retained.has_continuity = false;
    assert!(!allocation_rollup_authority(&source, range, &retained));
}

#[test]
fn daily_rollup_reuses_only_anchored_history_or_a_current_tail() {
    let range = Range {
        from: 86_401,
        to: 89_000,
    };
    let live = Allocation {
        running: true,
        cpu_millis: 1_000,
        memory_mib: 512,
        disk_gib: 10,
    };
    let mut source = AllocationRollupSource {
        sandbox: "sandbox-a",
        owner: "owner-a",
        revision: 12,
        created_at: 10,
        status: "running",
        allocation: &live,
    };
    let mut retained = RetainedAllocationRollup {
        version: 3,
        sandbox: "sandbox-a",
        owner: "owner-a",
        day: 86_400,
        range,
        source_watermark: 12,
        tail_seconds: 1,
        has_continuity: true,
        start_closed: false,
        complete: true,
    };
    source.status = "failed";
    assert!(!allocation_rollup_authority(&source, range, &retained));
    retained.tail_seconds = 0;
    assert!(allocation_rollup_authority(&source, range, &retained));
    retained.source_watermark = 13;
    assert!(!allocation_rollup_authority(&source, range, &retained));
    retained.source_watermark = 11;
    assert!(!allocation_rollup_authority(&source, range, &retained));
    retained.start_closed = true;
    assert!(allocation_rollup_authority(&source, range, &retained));
    retained.complete = false;
    assert!(!allocation_rollup_authority(&source, range, &retained));
    retained.complete = true;
    retained.start_closed = false;
    source.created_at = 86_401;
    assert!(allocation_rollup_authority(&source, range, &retained));
}

#[test]
fn daily_rollup_projects_only_an_exact_cache_miss() {
    let ids = ["sandbox-a", "sandbox-b", "sandbox-b"];
    assert!(allocation_rollup_raw_source(&ids, "sandbox-a"));
    assert!(allocation_rollup_raw_source(&ids, "sandbox-b"));
    assert!(!allocation_rollup_raw_source(&ids, "sandbox-bb"));
    assert!(!allocation_rollup_raw_source(&[], "sandbox-b"));
}

#[cfg(feature = "reporting")]
#[test]
fn daily_rollup_index_keeps_the_original_field_order() {
    assert_eq!(
        cma_usage::usage_rollups::INDEX_KEYS,
        [("sandbox_id", 1), ("day", 1)]
    );
}

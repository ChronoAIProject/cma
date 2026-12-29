use cma_usage::{project_interval, Allocation, UsageError, UsageTotals};
use vstd::prelude::*;

verus! {

pub fn check_project_interval() {
    let allocation = Allocation { running: true, cpu_millis: 250, memory_mib: 512, disk_gib: 8 };
    let whole = UsageTotals {
        uptime_seconds: 62, cpu_millis_seconds: 15_500, memory_mib_seconds: 31_744, disk_gib_seconds: 496,
    };
    let refused = project_interval(59, 121, &allocation, &whole, 61);
    assert(refused == Err(UsageError::InvalidTime)); // checks allocated_evidence::projection_rule as project_interval with check_project_interval in usage_compatibility::minute_evidence_refuses_cursor_before_source_quantity_and_preserves_wire_fields
    let last = project_interval(59, 121, &allocation, &whole, 120);
    assert(last is Ok);
    let page = last.unwrap();
    assert(page.complete && page.next_second == 121);
}

}

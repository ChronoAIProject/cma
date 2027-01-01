//! Admission, cleanup, and custody rules for a report job worker.
use crate::sandbox_metrics::ReportStatus;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("report_work_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(total => ensures report_chunk_add_rule(used, encoded, total)))]
pub fn report_chunk_add(used: i64, encoded: i64) -> Option<i64> {
    used.checked_add(encoded)
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures report_chunk_admitted_rule(bytes, limit, allowed)))]
pub fn report_chunk_admitted(bytes: i64, limit: i64) -> bool {
    bytes <= limit
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReportCleanupFamily {
    Rows,
    Charts,
    Projection,
}

#[cfg_attr(verus_keep_ghost, verus_spec(cleanup => ensures report_claim_cleanup_rule(old_projection, cleanup@)))]
pub fn report_claim_cleanup(old_projection: bool) -> [Option<ReportCleanupFamily>; 3] {
    use ReportCleanupFamily::*;
    [
        Some(Rows),
        Some(Charts),
        if old_projection {
            Some(Projection)
        } else {
            None
        },
    ]
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReportClaimFence<'a> {
    pub report_id: &'a str,
    pub generation: i64,
    pub holder: &'a str,
    pub state: &'static str,
    pub lease_time_field: &'static str,
    pub report_time_field: &'static str,
    pub later_than: &'static str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(fence => ensures report_claim_fence_rule(report_id, generation, holder, retained, &fence)))]
pub fn report_claim_fence<'a>(
    report_id: &'a str,
    generation: i64,
    holder: &'a str,
    retained: bool,
) -> ReportClaimFence<'a> {
    ReportClaimFence {
        report_id,
        generation,
        holder,
        state: if retained { "view_running" } else { "running" },
        lease_time_field: "$lease_until",
        report_time_field: "$logical_expires_at",
        later_than: "$gt",
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PressureDeferral {
    pub recent_seconds: u64,
    pub continuation_seconds: u64,
    pub retry_seconds: i64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures report_pressure_deferral_rule(generation, &plan)))]
pub fn report_pressure_deferral(generation: i64) -> Option<PressureDeferral> {
    if generation != 1 {
        return None;
    }
    Some(PressureDeferral {
        recent_seconds: 30,
        continuation_seconds: 70,
        retry_seconds: 5,
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReportFinishPlan {
    pub report_status: ReportStatus,
    pub complete: bool,
    pub ordinary_state: &'static str,
    pub retained_expiry: Option<u64>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures report_finish_plan_rule(success, view_expiry, &plan)))]
pub fn report_finish_plan(success: bool, view_expiry: Option<u64>) -> ReportFinishPlan {
    let (report_status, ordinary_state) = if success {
        (ReportStatus::Ready, "ready")
    } else {
        (ReportStatus::Failed, "failed")
    };
    ReportFinishPlan {
        report_status,
        complete: success,
        ordinary_state,
        retained_expiry: view_expiry,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReportClaimCandidate {
    pub state: &'static str,
    pub retained: bool,
    pub expired_lease: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReportClaimPlan {
    pub candidates: [ReportClaimCandidate; 4],
    pub expires_after: i64,
    pub expiry_operator: &'static str,
    pub lease_operator: &'static str,
    pub slot_seconds: u64,
    pub generation_step: i64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures report_claim_plan_rule(at, &plan)))]
pub fn report_claim_plan(at: u64) -> ReportClaimPlan {
    ReportClaimPlan {
        candidates: [
            ReportClaimCandidate {
                state: "pending",
                retained: false,
                expired_lease: false,
            },
            ReportClaimCandidate {
                state: "running",
                retained: false,
                expired_lease: true,
            },
            ReportClaimCandidate {
                state: "view_pending",
                retained: true,
                expired_lease: false,
            },
            ReportClaimCandidate {
                state: "view_running",
                retained: true,
                expired_lease: true,
            },
        ],
        expires_after: at as i64,
        expiry_operator: "$gt",
        lease_operator: "$lte",
        slot_seconds: 70,
        generation_step: 1,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReportRowStorage<'a> {
    pub report_id: &'a str,
    pub sandbox_id: &'a str,
    pub owner: &'a str,
    pub strip_lifecycle: bool,
    pub schema: i64,
    pub cleanup_grace: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures report_row_storage_rule(report_id, sandbox_id, owner, has_lifecycle, &plan)))]
pub fn report_row_storage<'a>(
    report_id: &'a str,
    sandbox_id: &'a str,
    owner: &'a str,
    has_lifecycle: bool,
) -> ReportRowStorage<'a> {
    ReportRowStorage {
        report_id,
        sandbox_id,
        owner,
        strip_lifecycle: has_lifecycle,
        schema: 1,
        cleanup_grace: 60,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReportChunkWrites {
    pub room: i64,
    pub rows: i64,
    pub charts: i64,
    pub insert_rows: bool,
    pub insert_charts: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => requires 0 <= bytes <= limit, ensures report_chunk_writes_rule(bytes, limit, rows, charts, &plan)))]
pub fn report_chunk_writes(
    bytes: i64,
    limit: i64,
    rows: usize,
    charts: usize,
) -> ReportChunkWrites {
    ReportChunkWrites {
        room: limit - bytes,
        rows: rows as i64,
        charts: charts as i64,
        insert_rows: rows != 0,
        insert_charts: charts != 0,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReportSortValue<'a> {
    Lowercase(&'a str),
    Text(&'a str),
    Signed(i64),
    Number(u64),
    Missing,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReportSortFields<'a> {
    pub name: &'a str,
    pub owner: &'a str,
    pub status_override: Option<&'a str>,
    pub status_fallback: &'a str,
    pub last_activity: Option<u64>,
    pub cpu_mean: Option<u64>,
    pub memory_mean: Option<u64>,
    pub disk_latest: Option<u64>,
    pub allocated_cpu: u64,
    pub allocated_memory: u64,
    pub allocated_disk: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(value => ensures report_sort_allocated_rule(bits, &value)))]
pub fn report_sort_allocated(bits: u64) -> ReportSortValue<'static> {
    if bits & 0x7ff0_0000_0000_0000 == 0x7ff0_0000_0000_0000 {
        ReportSortValue::Missing
    } else {
        ReportSortValue::Number(bits)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures report_row_sort_plan_rule(&fields, plan@)))]
pub fn report_row_sort_plan<'a>(
    fields: ReportSortFields<'a>,
) -> [(&'static str, ReportSortValue<'a>); 10] {
    use ReportSortValue::*;
    [
        ("name", Lowercase(fields.name)),
        ("owner", Text(fields.owner)),
        (
            "status",
            Text(match fields.status_override {
                Some(status) => status,
                None => fields.status_fallback,
            }),
        ),
        (
            "last_activity_at",
            match fields.last_activity {
                Some(at) => Signed(at as i64),
                None => Missing,
            },
        ),
        (
            "cpu_mean_cores",
            match fields.cpu_mean {
                Some(bits) => Number(bits),
                None => Missing,
            },
        ),
        (
            "memory_mean_bytes",
            match fields.memory_mean {
                Some(bits) => Number(bits),
                None => Missing,
            },
        ),
        (
            "disk_latest_bytes",
            match fields.disk_latest {
                Some(bits) => Number(bits),
                None => Missing,
            },
        ),
        (
            "allocated_cpu_core_hours",
            report_sort_allocated(fields.allocated_cpu),
        ),
        (
            "allocated_memory_gib_hours",
            report_sort_allocated(fields.allocated_memory),
        ),
        (
            "allocated_disk_gib_hours",
            report_sort_allocated(fields.allocated_disk),
        ),
    ]
}

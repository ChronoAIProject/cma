verus! {

pub open spec fn report_chunk_add_rule(used: i64, encoded: i64, total: Option<i64>) -> bool {
    let sum = used as int + encoded as int;
    &&& total.is_some() <==> i64::MIN as int <= sum <= i64::MAX as int
    &&& total matches Some(bytes) ==> bytes as int == sum
}

pub open spec fn report_chunk_admitted_rule(bytes: i64, limit: i64, allowed: bool) -> bool {
    allowed <==> bytes <= limit
}

pub open spec fn report_claim_cleanup_rule(old_projection: bool, cleanup: Seq<Option<ReportCleanupFamily>>) -> bool {
    &&& cleanup.len() == 3
    &&& cleanup[0] matches Some(ReportCleanupFamily::Rows)
    &&& cleanup[1] matches Some(ReportCleanupFamily::Charts)
    &&& (cleanup[2] matches Some(ReportCleanupFamily::Projection)) <==> old_projection
    &&& cleanup[2].is_none() <==> !old_projection
}

pub open spec fn report_claim_fence_rule(
    report_id: &str, generation: i64, holder: &str, retained: bool, fence: &ReportClaimFence<'_>,
) -> bool {
    &&& fence.report_id@ == report_id@
    &&& fence.generation == generation
    &&& fence.holder@ == holder@
    &&& retained ==> fence.state@ == "view_running"@
    &&& !retained ==> fence.state@ == "running"@
    &&& fence.lease_time_field@ == "$lease_until"@
    &&& fence.report_time_field@ == "$logical_expires_at"@
    &&& fence.later_than@ == "$gt"@
}

pub open spec fn report_pressure_deferral_rule(generation: i64, plan: &Option<PressureDeferral>) -> bool {
    &&& plan.is_some() <==> generation == 1
    &&& *plan matches Some(deferral) ==> {
        &&& deferral.recent_seconds == 30
        &&& deferral.continuation_seconds == 70
        &&& deferral.retry_seconds == 5
    }
}

pub open spec fn report_finish_plan_rule(success: bool, view_expiry: Option<u64>, plan: &ReportFinishPlan) -> bool {
    &&& plan.complete == success
    &&& plan.retained_expiry == view_expiry
    &&& success ==> plan.report_status is Ready && plan.ordinary_state@ == "ready"@
    &&& !success ==> plan.report_status is Failed && plan.ordinary_state@ == "failed"@
}

pub open spec fn claim_candidate_rule(candidate: ReportClaimCandidate, state: &str, retained: bool, expired_lease: bool) -> bool {
    candidate.state@ == state@ && candidate.retained == retained && candidate.expired_lease == expired_lease
}

pub open spec fn report_claim_plan_rule(at: u64, plan: &ReportClaimPlan) -> bool {
    &&& plan.expires_after == at as i64
    &&& plan.expiry_operator@ == "$gt"@
    &&& plan.lease_operator@ == "$lte"@
    &&& plan.slot_seconds == 70
    &&& plan.generation_step == 1
    &&& claim_candidate_rule(plan.candidates@[0], "pending", false, false)
    &&& claim_candidate_rule(plan.candidates@[1], "running", false, true)
    &&& claim_candidate_rule(plan.candidates@[2], "view_pending", true, false)
    &&& claim_candidate_rule(plan.candidates@[3], "view_running", true, true)
}

pub open spec fn report_row_storage_rule(report_id: &str, sandbox_id: &str, owner: &str, has_lifecycle: bool, plan: &ReportRowStorage<'_>) -> bool {
    &&& plan.report_id@ == report_id@
    &&& plan.sandbox_id@ == sandbox_id@
    &&& plan.owner@ == owner@
    &&& plan.strip_lifecycle == has_lifecycle
    &&& plan.schema == 1
    &&& plan.cleanup_grace == 60
}

pub open spec fn report_chunk_writes_rule(bytes: i64, limit: i64, rows: usize, charts: usize, plan: &ReportChunkWrites) -> bool {
    &&& plan.room as int + bytes == limit
    &&& plan.rows == rows as i64 && plan.charts == charts as i64
    &&& plan.insert_rows <==> rows != 0
    &&& plan.insert_charts <==> charts != 0
}

pub open spec fn report_sort_allocated_rule(bits: u64, value: &ReportSortValue<'_>) -> bool {
    &&& (*value is Missing) <==> bits & 0x7ff0_0000_0000_0000u64 == 0x7ff0_0000_0000_0000u64
    &&& !(*value is Missing) ==> *value == ReportSortValue::Number(bits)
}

pub open spec fn report_row_sort_plan_rule(fields: &ReportSortFields<'_>, plan: Seq<(&str, ReportSortValue<'_>)>) -> bool {
    &&& plan.len() == 10
    &&& plan[0].0@ == "name"@ && (plan[0].1 matches ReportSortValue::Lowercase(value) && value@ == fields.name@)
    &&& plan[1].0@ == "owner"@ && (plan[1].1 matches ReportSortValue::Text(value) && value@ == fields.owner@)
    &&& plan[2].0@ == "status"@ && (plan[2].1 matches ReportSortValue::Text(value)
        && value@ == (match fields.status_override { Some(status) => status, None => fields.status_fallback })@)
    &&& plan[3].0@ == "last_activity_at"@ && (match fields.last_activity {
        Some(at) => plan[3].1 == ReportSortValue::Signed(at as i64),
        None => plan[3].1 is Missing,
    })
    &&& plan[4].0@ == "cpu_mean_cores"@ && optional_report_number(fields.cpu_mean, plan[4].1)
    &&& plan[5].0@ == "memory_mean_bytes"@ && optional_report_number(fields.memory_mean, plan[5].1)
    &&& plan[6].0@ == "disk_latest_bytes"@ && optional_report_number(fields.disk_latest, plan[6].1)
    &&& plan[7].0@ == "allocated_cpu_core_hours"@ && report_sort_allocated_rule(fields.allocated_cpu, &plan[7].1)
    &&& plan[8].0@ == "allocated_memory_gib_hours"@ && report_sort_allocated_rule(fields.allocated_memory, &plan[8].1)
    &&& plan[9].0@ == "allocated_disk_gib_hours"@ && report_sort_allocated_rule(fields.allocated_disk, &plan[9].1)
}

pub open spec fn optional_report_number(bits: Option<u64>, value: ReportSortValue<'_>) -> bool {
    &&& (value is Missing) <==> bits.is_none()
    &&& bits matches Some(bits) ==> value == ReportSortValue::Number(bits)
}

}

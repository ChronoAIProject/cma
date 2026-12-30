verus! {

pub open spec fn report_reuse_rule(
    read: ReportRead, failed: bool, retired: bool, expires: u64, at: u64,
    retire_after: Option<i64>, result: ReportReuse,
) -> bool {
    let deadline_passed = retired || expires <= at;
    let grace_ended = retire_after matches Some(until) && until <= at as i64;
    let expired = match read {
        ReportRead::ById => deadline_passed || grace_ended,
        ReportRead::ByQuery => deadline_passed && !failed,
    };
    match result {
        ReportReuse::Expired => expired,
        ReportReuse::Unavailable => !expired && failed,
        ReportReuse::Reuse => !expired && !failed,
    }
}

pub open spec fn report_admission_room_rule(budget: &AdmissionBudget, global: i64, tenant: i64, queued: u64, accepted: bool) -> bool {
    let requested = budget.report_bytes as int;
    let over_bytes = tenant as int + requested > budget.tenant_bytes
        || global as int + requested > budget.global_bytes;
    !accepted <==> queued >= budget.queue || over_bytes
}

}

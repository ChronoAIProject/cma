use cma_usage::{report_admission_room, report_reuse, AdmissionBudget, ReportRead, ReportReuse};
use vstd::prelude::*;

verus! {

fn check_report_reuse() {
    let by_hash = report_reuse(ReportRead::ByQuery, true, false, 60, 60, None);
    assert(by_hash is Unavailable); // checks report_reuse_rule as export_report_reuse with check_report_reuse in report_admission::ordinary_report_preserves_reuse_and_reservation_priority
    let by_id = report_reuse(ReportRead::ById, true, false, 60, 60, None);
    assert(by_id is Expired);
    let id_grace = report_reuse(ReportRead::ById, false, false, 120, 60, Some(60));
    let hash_grace = report_reuse(ReportRead::ByQuery, false, false, 120, 60, Some(60));
    assert(id_grace is Expired && hash_grace is Reuse);
    let retired = report_reuse(ReportRead::ByQuery, false, true, 120, 60, None);
    assert(retired is Expired);
}

fn check_report_admission_room() {
    let budget = AdmissionBudget { global_bytes: 450, tenant_bytes: 300, report_bytes: 200, queue: 8 };
    let exact = report_admission_room(&budget, 250, 100, 7);
    let next = report_admission_room(&budget, 250, 100, 8);
    assert(!next); // checks report_admission_room_rule as export_report_admission_room with check_report_admission_room in report_admission::ordinary_report_preserves_reuse_and_reservation_priority
    let global = report_admission_room(&budget, 251, 100, 7);
    let tenant = report_admission_room(&budget, 250, 101, 7);
    assert(exact && !global && !tenant);
}

}

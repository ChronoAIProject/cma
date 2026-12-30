use cma_usage::{
    report_admission_rules::{report_admission_room, report_reuse, ReportRead, ReportReuse},
    AdmissionBudget,
};

#[test]
fn ordinary_report_preserves_reuse_and_reservation_priority() {
    assert_eq!(
        report_reuse(ReportRead::ByQuery, true, false, 60, 60, None),
        ReportReuse::Unavailable,
    );
    assert_eq!(
        report_reuse(ReportRead::ById, true, false, 60, 60, None),
        ReportReuse::Expired,
    );
    assert_eq!(
        report_reuse(ReportRead::ById, false, false, 120, 60, Some(60)),
        ReportReuse::Expired,
    );
    assert_eq!(
        report_reuse(ReportRead::ById, false, false, 120, 60, Some(61)),
        ReportReuse::Reuse,
    );
    assert_eq!(
        report_reuse(ReportRead::ByQuery, false, false, 120, 60, Some(60)),
        ReportReuse::Reuse,
    );
    assert_eq!(
        report_reuse(ReportRead::ByQuery, false, true, 120, 60, None),
        ReportReuse::Expired,
    );

    let budget = AdmissionBudget {
        global_bytes: 450,
        tenant_bytes: 300,
        report_bytes: 200,
        queue: 8,
    };
    assert!(report_admission_room(&budget, 250, 100, 7));
    assert!(!report_admission_room(&budget, 251, 100, 7));
    assert!(!report_admission_room(&budget, 250, 101, 7));
    assert!(!report_admission_room(&budget, 250, 100, 8));
    assert!(!report_admission_room(&budget, i64::MAX, 100, 7));
}

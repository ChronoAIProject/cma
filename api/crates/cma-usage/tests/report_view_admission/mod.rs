use cma_usage::{
    report_view_admission::{
        check_view_pointer, report_reservation_room, report_view_capacity, report_view_revision,
        ViewCapacity,
    },
    sandbox_metrics::{MetricsError, Scope},
};
use mongodb::bson::doc;

#[test]
fn view_admission_keeps_exact_custody_and_capacity() {
    let scope = Scope {
        principal: "fixture-owner".into(),
        admin: false,
    };
    let pointer = doc! {
        "document_schema_version":1_i64,"kind":"retained_view_v1",
        "principal":"fixture-owner","admin":false,
    };
    assert!(check_view_pointer(&pointer, 1, &scope).is_ok());
    assert!(matches!(
        check_view_pointer(&pointer, 2, &scope),
        Err(MetricsError::Unavailable)
    ));
    for changes in [
        doc! {"kind":"unknown"},
        doc! {"principal":"Fixture-owner"},
        doc! {"admin":true},
        doc! {"document_schema_version":1_i32},
    ] {
        let mut changed = pointer.clone();
        changed.extend(changes);
        assert!(matches!(
            check_view_pointer(&changed, 1, &scope),
            Err(MetricsError::Unavailable)
        ));
    }

    assert!(report_view_capacity(ViewCapacity::Pointers, 63, 7));
    assert!(!report_view_capacity(ViewCapacity::Pointers, 64, 7));
    assert!(!report_view_capacity(ViewCapacity::Pointers, 63, 8));
    assert!(report_view_capacity(ViewCapacity::Jobs, 511, 63));
    assert!(!report_view_capacity(ViewCapacity::Jobs, 512, 63));
    assert!(!report_view_capacity(ViewCapacity::Jobs, 511, 64));

    assert!(report_reservation_room(90, 100, 10));
    assert!(!report_reservation_room(91, 100, 10));
    assert!(!report_reservation_room(i64::MAX, i64::MAX, 1));
    assert_eq!(report_view_revision(None), Some(1));
    assert_eq!(report_view_revision(Some(i64::MAX - 1)), Some(i64::MAX));
    assert_eq!(report_view_revision(Some(i64::MAX)), None);
}

use cma_usage::{
    report_row::{row_document_with_status, row_sort_keys_with_status},
    sandbox_metrics::{
        Aggregate, AllocatedPeriod, Billing, Capacity, Measured, Measurement, Metric, Owner, Row,
        UsageLifecycleAvailability, UsageMetricLifecycle,
    },
};
use mongodb::bson::Bson;

#[test]
fn report_row_persistence_and_sort_precedence() {
    let report = super::report_finish::report_fixture();
    let observe = |metric| Measurement::project(&Aggregate::default(), metric, 180, true, 0.0);
    let mut row = Row {
        sandbox_id: "sandbox".into(),
        name: "Étage".into(),
        owner: Owner {
            subject: "fixture-owner".into(),
            display_name: None,
        },
        status: "running".into(),
        lifecycle: Some(UsageMetricLifecycle {
            availability: UsageLifecycleAvailability::Authoritative,
            status: Some("sleeping".into()),
            operation_purpose: None,
            parked_runtime_update: Some(true),
        }),
        runtime_version: None,
        agent_count: 0,
        last_activity_at: None,
        allocation: Capacity::default(),
        allocated_period: AllocatedPeriod {
            cpu_core_hours: 0.0,
            memory_gib_hours: f64::INFINITY,
            disk_gib_hours: f64::NAN,
            ..Default::default()
        },
        measured: Measured {
            cpu: observe(Metric::Cpu),
            memory: observe(Metric::Memory),
            disk: observe(Metric::Disk),
        },
        billing: Billing::default(),
        shared_sandbox_usage: false,
    };
    let stored = row_document_with_status(&report, &row, None).unwrap();
    assert_eq!(stored.get_str("_id").unwrap(), "fixture-report:sandbox");
    assert_eq!(stored.get_i64("document_schema_version").unwrap(), 1);
    assert_eq!(
        stored
            .get_datetime("expires_at")
            .unwrap()
            .timestamp_millis(),
        360_000
    );
    assert_eq!(stored.get_str("owner").unwrap(), "fixture-owner");
    let record = stored.get_document("record").unwrap();
    assert_eq!(record.get_str("status").unwrap(), "running");
    assert!(!record.contains_key("lifecycle"));
    let sorts = stored.get_document("sorts").unwrap();
    let nulls = stored.get_document("nulls").unwrap();
    assert_eq!(sorts.get_str("name").unwrap(), "étage");
    assert_eq!(sorts.get_str("status").unwrap(), "failed");
    assert_eq!(sorts.get_f64("allocated_cpu_core_hours").unwrap(), 0.0);
    assert!(!nulls.get_bool("allocated_cpu_core_hours").unwrap());
    for field in [
        "allocated_memory_gib_hours",
        "allocated_disk_gib_hours",
        "last_activity_at",
    ] {
        assert_eq!(sorts.get(field), Some(&Bson::Null));
        assert!(nulls.get_bool(field).unwrap());
    }

    let (supplied, _) = row_sort_keys_with_status(&row, Some(""));
    assert_eq!(supplied.get_str("status").unwrap(), "");
    row.lifecycle = Some(UsageMetricLifecycle::unavailable());
    let (unavailable, _) = row_sort_keys_with_status(&row, None);
    assert_eq!(unavailable.get_str("status").unwrap(), "unavailable");
    row.lifecycle = None;
    let (fallback, _) = row_sort_keys_with_status(&row, None);
    assert_eq!(fallback.get_str("status").unwrap(), "running");
}

use cma_sandbox_domain::lease::MajorOpKind;
use cma_usage::{
    report_lifecycle::{
        apply_live_observation, fallback_sort_key, LifecycleRead, ReportLifecycleObservation,
    },
    report_lifecycle_rules::{
        hydration_has_rows, hydration_reply, hydration_source, inventory_status,
        lifecycle_batch_size, report_operation_purpose, HydrationSource, LiveStatus,
        ReportStatusClass,
    },
    sandbox_metrics::{
        Aggregate, Measured, Measurement, Metric, Owner, Row, UsageLifecycleAvailability,
        UsageMetricLifecycle,
    },
};

fn row(status: &str) -> Row {
    let empty = Aggregate::default();
    Row {
        sandbox_id: "sandbox-a".into(),
        name: "Sandbox A".into(),
        owner: Owner {
            subject: "owner".into(),
            display_name: None,
        },
        status: status.into(),
        lifecycle: None,
        runtime_version: None,
        agent_count: 0,
        last_activity_at: None,
        allocation: Default::default(),
        allocated_period: Default::default(),
        measured: Measured {
            cpu: Measurement::project(&empty, Metric::Cpu, 0, false, 0.0),
            memory: Measurement::project(&empty, Metric::Memory, 0, false, 0.0),
            disk: Measurement::project(&empty, Metric::Disk, 0, false, 0.0),
        },
        billing: Default::default(),
        shared_sandbox_usage: false,
    }
}

#[test]
fn report_inventory_checks_owner_before_live_status_and_keeps_retired_fallback() {
    let parked = Some(LiveStatus {
        owner: "owner",
        status: "active",
        parked: true,
    });
    assert_eq!(
        inventory_status("owner", "active", false, parked),
        ReportStatusClass::Known("failed")
    );
    assert_eq!(
        inventory_status("other", "active", false, parked),
        ReportStatusClass::Unavailable
    );
    assert_eq!(
        inventory_status("other", "retired", false, parked),
        ReportStatusClass::Known("retired")
    );
    assert_eq!(
        inventory_status("owner", "retired", true, parked),
        ReportStatusClass::Unavailable
    );
    assert!(ReportStatusClass::Known("active").matches_filter("active"));
    assert!(!ReportStatusClass::Known("active").matches_filter("paused"));
    assert!(!ReportStatusClass::Unavailable.matches_filter("unavailable"));
    assert_eq!(ReportStatusClass::Known("active").sort_key(), "active");
    assert_eq!(ReportStatusClass::Unavailable.sort_key(), "unavailable");
}

#[test]
fn report_hydration_displays_current_operation_only_for_the_actual_owner() {
    let mut live = row("active");
    let mut foreign = row("retired");
    foreign.owner.subject = "foreign".into();
    let mut retired = row("retired");
    let mut corrupt = row("retired");
    let observed = ReportLifecycleObservation::Live(LifecycleRead {
        id: "sandbox-a".into(),
        owner: "owner".into(),
        status: "paused",
        operation: Some(MajorOpKind::UpdateSandboxImage),
        parked: true,
    });
    apply_live_observation(&mut live, Some(&observed));
    apply_live_observation(&mut foreign, Some(&observed));
    apply_live_observation(&mut retired, None);
    apply_live_observation(&mut corrupt, Some(&ReportLifecycleObservation::Unavailable));
    assert_eq!(live.status, "paused");
    assert_eq!(
        live.lifecycle,
        Some(UsageMetricLifecycle {
            availability: UsageLifecycleAvailability::Authoritative,
            status: Some("paused".into()),
            operation_purpose: Some("image_rotation".into()),
            parked_runtime_update: Some(true),
        })
    );
    assert_eq!(foreign.status, "retired");
    assert_eq!(foreign.lifecycle, Some(UsageMetricLifecycle::unavailable()));
    assert_eq!(corrupt.lifecycle, Some(UsageMetricLifecycle::unavailable()));
    assert_eq!(
        retired.lifecycle,
        Some(UsageMetricLifecycle {
            availability: UsageLifecycleAvailability::Authoritative,
            status: Some("retired".into()),
            operation_purpose: None,
            parked_runtime_update: Some(false),
        })
    );
    assert_eq!(
        report_operation_purpose(Some(MajorOpKind::PauseSandbox)),
        Some("pause")
    );
    assert_eq!(
        report_operation_purpose(Some(MajorOpKind::ReviveSandbox)),
        Some("revive")
    );
    assert_eq!(report_operation_purpose(Some(MajorOpKind::Turn)), None);
}

#[test]
fn report_sort_fallback_respects_unavailable_and_parked_lifecycle_first() {
    let mut saved = row("active");
    assert_eq!(fallback_sort_key(&saved), "active");
    saved.lifecycle = Some(UsageMetricLifecycle::unavailable());
    assert_eq!(fallback_sort_key(&saved), "unavailable");
    saved.lifecycle = Some(UsageMetricLifecycle {
        availability: UsageLifecycleAvailability::Authoritative,
        status: Some("paused".into()),
        operation_purpose: None,
        parked_runtime_update: Some(true),
    });
    assert_eq!(fallback_sort_key(&saved), "failed");
    saved.lifecycle.as_mut().unwrap().parked_runtime_update = Some(false);
    assert_eq!(fallback_sort_key(&saved), "paused");
    saved.lifecycle.as_mut().unwrap().status = None;
    assert_eq!(fallback_sort_key(&saved), "active");
}

#[test]
fn report_hydration_separates_held_ids_read_failures_and_driver_count() {
    assert!(!hydration_has_rows(0));
    assert!(hydration_has_rows(1));
    assert_eq!(lifecycle_batch_size(17), 17);
    assert_eq!(lifecycle_batch_size(u32::MAX as usize), u32::MAX);
    if let Some(large) = (u32::MAX as usize).checked_add(1) {
        assert_eq!(lifecycle_batch_size(large), 200);
    }
    assert!(hydration_source(None, true).is_none());
    assert!(matches!(
        hydration_source(Some("held"), true),
        Some(HydrationSource::Hold("held"))
    ));
    assert!(matches!(
        hydration_source(Some("live"), false),
        Some(HydrationSource::Decode("live"))
    ));
    assert_eq!(hydration_reply::<_, (), ()>(Ok(Ok(42))), Some(42));
    assert_eq!(hydration_reply::<u64, _, ()>(Ok(Err("store"))), None);
    assert_eq!(hydration_reply::<u64, (), _>(Err("timeout")), None);
}

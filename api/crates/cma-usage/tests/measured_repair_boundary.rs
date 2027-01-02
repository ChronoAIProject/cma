use cma_usage::{measured_prepare_rules::MeasuredPrepareResource, measured_repair_rules::*};

#[test]
fn retained_scope_requires_the_original_issuer() {
    let scope = MeasuredRepairSource {
        stream: "measured",
        epoch: "epoch",
        owner: "owner",
        issuer: "issuer",
        namespace: "scope",
        sandbox: "sandbox",
    };
    let other = MeasuredRepairSource {
        issuer: "wrong",
        ..scope
    };
    let retained = MeasuredRepairManifest {
        version: 1,
        hold: None,
        minute: 120,
        source: "allocated",
        scope,
    };
    let held = MeasuredRepairManifest {
        hold: Some("lifecycle_gap"),
        ..retained
    };
    assert!(measured_repair_scope(&retained, &scope, "allocated", 120));
    assert!(!measured_repair_scope(&retained, &other, "allocated", 120));
    assert!(!measured_repair_scope(&held, &scope, "allocated", 120));
    assert!(!measured_repair_scope(&retained, &scope, "allocated", 180));
    assert!(!measured_repair_scope(&retained, &scope, "foreign", 120));
}

#[test]
fn same_event_does_not_authorize_changed_resource() {
    let resource = MeasuredPrepareResource {
        runtime_id: Some("runtime"),
        runtime_generation: Some(4),
        home_id: Some("home"),
        home_generation: Some("current"),
    };
    let home_changed = MeasuredPrepareResource {
        home_generation: Some("old"),
        ..resource
    };
    let runtime_changed = MeasuredPrepareResource {
        runtime_generation: Some(3),
        ..resource
    };
    assert!(measured_repair_predecessor(
        "event", "event", resource, resource
    ));
    assert!(!measured_repair_predecessor(
        "other", "event", resource, resource
    ));
    assert!(!measured_repair_predecessor(
        "event",
        "event",
        resource,
        home_changed
    ));
    assert!(!measured_repair_predecessor(
        "event",
        "event",
        resource,
        runtime_changed
    ));
}

#[test]
fn completed_requests_do_not_reenter_repair() {
    use MeasuredRepairRequestPlan::{Apply, Complete, Preview};
    assert_eq!(measured_repair_request_plan(true, true), Complete);
    assert_eq!(measured_repair_request_plan(true, false), Complete);
    assert_eq!(measured_repair_request_plan(false, true), Apply);
    assert_eq!(measured_repair_request_plan(false, false), Preview);
}

#[test]
fn failed_repair_takes_precedence_over_release() {
    assert_eq!(
        measured_repair_finish(Err("work"), Err("release")),
        Err("work")
    );
    assert_eq!(
        measured_repair_finish(Ok(true), Err("release")),
        Err("release")
    );
    assert_eq!(measured_repair_finish::<&str>(Ok(false), Ok(())), Ok(false));
}

#[test]
fn key_admission_keeps_the_original_wire_format_and_upper_minute() {
    let id = "00000000-0000-4000-e000-000000000002";
    let evidence = "a".repeat(64);
    assert!(measured_repair_admission(
        id,
        id,
        &evidence,
        9_223_372_036_854_660
    ));
    assert!(!measured_repair_admission(
        id,
        id,
        &evidence,
        9_223_372_036_854_720
    ));
    assert!(!measured_repair_admission(id, id, &evidence, 121));
    assert!(!measured_repair_admission(id, "not-an-id", &evidence, 120));
    assert!(!measured_repair_admission(
        id,
        id,
        &evidence.to_uppercase(),
        120
    ));
}

#[test]
fn repair_waits_for_the_hold_read_and_refuses_malformed_completion() {
    use MeasuredRepairAttempt::{Complete, Corrupt, Pending, Publish, ReadHold};
    assert_eq!(measured_repair_attempt(None, None), Corrupt);
    assert_eq!(measured_repair_attempt(Some(true), None), Complete);
    assert_eq!(measured_repair_attempt(Some(false), None), ReadHold);
    assert_eq!(measured_repair_attempt(Some(false), Some(true)), Pending);
    assert_eq!(measured_repair_attempt(Some(false), Some(false)), Publish);
}

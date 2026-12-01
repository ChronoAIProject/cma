//! Capturing a variable deadline must still prove the public ninety-second bound.
use serde_json::Value;

pub(super) fn validate(value: &Value) {
    if let Some(result) = value.pointer("/lifecycle/result") {
        assert!(result.get("blocked_retirement_step").is_none());
        if let Some(operation) = value.pointer("/lifecycle/operation/op_id") {
            assert_eq!(&result["operation_id"], operation);
        }
        if result["code"] == "lifecycle_failed_admission_unavailable" {
            assert_eq!(result["state"], "failed");
            assert_eq!(result["continuing"], false);
            for field in [
                "operation_id",
                "started_at",
                "result_due_at",
                "retry_after_seconds",
            ] {
                assert!(result.get(field).is_none());
            }
            return;
        }
        if value["status"] == "retiring" && result.get("operation_id").is_none() {
            // Older Retiring records may lack a durable admission timestamp.
            assert!(result["owner_slot_released"].is_boolean());
            assert_eq!(result["actions"], serde_json::json!(["observe"]));
            assert!(result.get("started_at").is_none());
            assert!(result.get("result_due_at").is_none());
            if result["code"] == "retirement_retry_exhausted" {
                assert_eq!(result["state"], "failed");
                assert_eq!(result["continuing"], false);
                assert!(result.get("retry_after_seconds").is_none());
            } else {
                assert!(result.get("code").is_none());
                assert_eq!(result["state"], "in_progress");
                assert_eq!(result["continuing"], true);
                assert_eq!(result["retry_after_seconds"], 5);
            }
            return;
        }
        let seconds = |key: &str| {
            layer2_core::seconds_from_rfc3339(result[key].as_str().expect("timestamp is a string"))
                .expect("valid lifecycle timestamp")
        };
        assert_eq!(
            seconds("result_due_at").checked_sub(seconds("started_at")),
            Some(90)
        );
    }
    match value {
        Value::Array(items) => items.iter().for_each(validate),
        Value::Object(fields) => fields.values().for_each(validate),
        _ => {}
    }
}

#[test]
fn variable_deadline_captures_cannot_hide_a_reset_or_extended_budget() {
    let mut body = serde_json::json!({"lifecycle":{"result":{
        "started_at":"2026-09-05T00:00:00Z", "result_due_at":"2026-09-05T00:01:30Z"
    }}});
    validate(&body);
    for due in ["2026-09-05T00:05:00Z", "2026-09-05T00:00:00Z", "unknown"] {
        body["lifecycle"]["result"]["result_due_at"] = due.into();
        assert!(std::panic::catch_unwind(|| validate(&body)).is_err());
    }
}

#[test]
fn a_current_operation_cannot_present_a_previous_result() {
    let mut body = serde_json::json!({"lifecycle":{
        "operation":{"op_id":"current"},
        "result":{
            "operation_id":"current",
            "started_at":"2026-09-05T00:00:00Z",
            "result_due_at":"2026-09-05T00:01:30Z"
        }
    }});
    validate(&body);
    body["lifecycle"]["result"]["operation_id"] = "previous".into();
    assert!(std::panic::catch_unwind(|| validate(&body)).is_err());
}

#[test]
fn hierarchy_status_schemas_match_canonical_wire_values() {
    use crate::rest::instances_openapi_shapes::{
        OwnerAgentSummaryView, OwnerWorkspaceSummaryView, SandboxView, WorkspaceView,
        AGENT_STATUSES, SANDBOX_STATUSES, WORKSPACE_STATUSES,
    };
    use serde_json::{json, to_value};
    use utoipa::PartialSchema;

    for (schema, canonical) in [
        (SandboxView::schema(), json!(SANDBOX_STATUSES)),
        (WorkspaceView::schema(), json!(WORKSPACE_STATUSES)),
        (
            OwnerWorkspaceSummaryView::schema(),
            json!(WORKSPACE_STATUSES),
        ),
        (OwnerAgentSummaryView::schema(), json!(AGENT_STATUSES)),
    ] {
        let schema = to_value(schema).unwrap();
        assert_eq!(schema["properties"]["status"]["enum"], canonical);
    }
}

#[test]
fn failed_result_wire_fixture_omits_retry_after() {
    use layer2_core::sandbox::{
        SandboxLifecycleAdmission, SandboxLifecycleResult, SandboxStatus, TypedFailure,
    };
    use std::time::{Duration, UNIX_EPOCH};

    let admission = SandboxLifecycleAdmission {
        operation_id: "original".into(),
        requested_at: "2026-11-16T00:00:00Z".into(),
    };
    let failed_at = "2026-11-16T00:01:30Z";
    let mut sandbox = crate::rest::agents_tests::sandbox("sbx_failed", "owner");
    sandbox
        .transition(
            SandboxStatus::Failed,
            failed_at.into(),
            Some(TypedFailure {
                class: "lifecycle_failed".into(),
                detail: "Sandbox lifecycle failed".into(),
            }),
        )
        .unwrap();
    let seconds = layer2_core::seconds_from_rfc3339(failed_at).unwrap();
    let observed = SandboxLifecycleResult::observe_with_admission(
        &sandbox,
        None,
        Some(&admission),
        UNIX_EPOCH + Duration::from_secs(seconds),
        true,
    )
    .unwrap();
    let result = crate::rest::instances_openapi_shapes::SandboxLifecycleResultView::from(observed);
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../tests/fixtures/lifecycle-result-failed.json"
    ))
    .unwrap();
    assert_eq!(serde_json::to_value(result).unwrap(), fixture);
}

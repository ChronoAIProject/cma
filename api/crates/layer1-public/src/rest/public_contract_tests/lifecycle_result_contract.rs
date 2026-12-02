//! Capturing a variable deadline must still prove the public ninety-second bound.
use serde_json::Value;

#[tokio::test]
async fn sandbox_detail_route_matches_shared_lifecycle_observations() {
    use crate::rest::agents_tests::seed_historical_capture;
    use crate::rest::instances_tests::{
        authenticated, failed_runtime_update_sandbox, fixture, json_response,
        runtime_update_tests::{
            native_runtime_update_sandbox, retained::reopen::paused_with_retained_home,
        },
        stored_sandbox,
    };
    use axum::http::{Method, StatusCode};
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
    use layer2_core::sandbox::store::SandboxStore;
    use layer2_core::sandbox::{RuntimeBinding, SandboxReviveCause, SandboxStatus};
    use serde_json::json;

    const AT: &str = "2026-09-05T00:00:00Z";
    let at_ms = i64::try_from(layer2_core::seconds_from_rfc3339(AT).unwrap()).unwrap() * 1000;
    let fixture = fixture(16);
    let mut observed = Vec::new();
    for (kind, status, phase, id) in [
        (
            MajorOpKind::ClaimPreparedSandbox,
            SandboxStatus::Provisioning,
            OpExecPhase::Executing,
            "claim-prepared",
        ),
        (
            MajorOpKind::ProvisionSandbox,
            SandboxStatus::Provisioning,
            OpExecPhase::Executing,
            "cold-create",
        ),
        (
            MajorOpKind::PauseSandbox,
            SandboxStatus::Pausing,
            OpExecPhase::Executing,
            "pause",
        ),
        (
            MajorOpKind::ReviveSandbox,
            SandboxStatus::Reviving,
            OpExecPhase::FencingRollback,
            "revive",
        ),
        (
            MajorOpKind::UpdateSandboxImage,
            SandboxStatus::Rotating,
            OpExecPhase::FencingRollback,
            "new-update",
        ),
        (
            MajorOpKind::RetireSandbox,
            SandboxStatus::Retiring,
            OpExecPhase::Executing,
            "retirement",
        ),
    ] {
        let mut sandbox = stored_sandbox(id, "owner", SandboxStatus::Active, 4);
        let mut lease =
            ActiveOpLease::successor(None, id.into(), kind, "fixture-worker".into(), at_ms)
                .unwrap();
        match kind {
            MajorOpKind::PauseSandbox => {
                sandbox = native_runtime_update_sandbox(sandbox, false);
                sandbox.begin_pause(AT.into(), None, lease.clone()).unwrap();
            }
            MajorOpKind::ReviveSandbox => {
                sandbox = paused_with_retained_home(sandbox);
                sandbox
                    .begin_revive(
                        SandboxReviveCause::ExplicitRequest,
                        AT.into(),
                        lease.clone(),
                    )
                    .unwrap();
            }
            MajorOpKind::UpdateSandboxImage => {
                sandbox = native_runtime_update_sandbox(sandbox, false);
                let target = "runtime-update-target".to_owned();
                assert!(sandbox
                    .request_runtime_update(target.clone(), false, AT.into())
                    .unwrap());
                sandbox
                    .begin_image_rotation(target, AT.into(), lease.clone())
                    .unwrap();
            }
            MajorOpKind::RetireSandbox => {
                sandbox.begin_retirement(AT.into(), lease.clone()).unwrap();
            }
            _ => sandbox.status = SandboxStatus::Provisioning,
        }
        lease.phase = phase;
        sandbox.hydrate_operation_lease(Some(lease));
        assert_eq!(sandbox.status, status);
        sandbox.validate().unwrap();
        let detail = read_detail(&fixture, sandbox).await;
        assert_eq!(detail["lifecycle"]["result"]["operation_id"], id);
        assert_ne!(
            detail["lifecycle"]["result"]["code"],
            "runtime_update_parked"
        );
        observed.push(json!({
            "status": detail["status"],
            "operation": detail["lifecycle"]["operation"]
        }));
    }

    let mut capturing = stored_sandbox("sbx_capture", "owner", SandboxStatus::Active, 4);
    capturing.runtime = Some(RuntimeBinding {
        boot_id: None,
        runtime_id: "fixture-runtime".into(),
        runtime_version: "fixture-image".into(),
        provision_generation: Some(1),
        bound_at: AT.into(),
    });
    capturing.lifecycle.runtime_generation_high_water = 1;
    seed_historical_capture(&mut capturing, AT);
    let detail = read_detail(&fixture, capturing).await;
    observed.push(json!({"status": detail["status"], "pause": detail["lifecycle"]["pause"]}));

    for (id, status) in [
        ("sbx_active", SandboxStatus::Active),
        ("sbx_paused", SandboxStatus::Paused),
    ] {
        let detail = read_detail(&fixture, failed_runtime_update_sandbox(id, status)).await;
        assert!(detail["lifecycle"].get("operation").is_none());
        observed.push(json!({"status": detail["status"], "result": detail["lifecycle"]["result"]}));
    }
    let expected: Vec<Value> = serde_json::from_str(include_str!(
        "../../../tests/fixtures/sandbox-lifecycle-observations.json"
    ))
    .unwrap();
    assert_eq!(observed, expected);
    let document = serde_json::to_value(crate::rest::openapi::document()).unwrap();
    let properties = document
        .pointer("/components/schemas/SandboxLifecycleResultView/properties")
        .and_then(Value::as_object)
        .expect("public Sandbox lifecycle result properties");
    assert!(properties.contains_key("owner_slot_released"));
    assert!(properties.contains_key("operation_id"));
    assert!(properties.contains_key("actions"));
    assert!(!properties.contains_key("blocked_retirement_step"));

    async fn read_detail(
        fixture: &crate::rest::instances_tests::Fixture,
        mut sandbox: layer2_core::sandbox::Sandbox,
    ) -> Value {
        let path = format!("/api/v1/sandboxes/{}", sandbox.id);
        sandbox.revision = 1;
        fixture.store.create_sandbox(sandbox).await.unwrap();
        let (status, body) = json_response(
            &fixture.router,
            authenticated(Method::GET, &path, None, None),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body
    }
}

pub(super) fn validate(value: &Value) {
    if let Some(result) = value.pointer("/lifecycle/result") {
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
fn failed_result_wire_fixture_omits_retry_after() {
    use layer2_core::sandbox::{
        SandboxLifecycleAction, SandboxLifecycleResult, SandboxLifecycleResultState,
    };
    let result = crate::rest::instances_openapi_shapes::SandboxLifecycleResultView::from(
        SandboxLifecycleResult {
            state: SandboxLifecycleResultState::Failed,
            code: Some("lifecycle_failed"),
            operation_id: Some("original".into()),
            started_at: Some("2026-11-16T00:00:00Z".into()),
            result_due_at: Some("2026-11-16T00:01:30Z".into()),
            continuing: false,
            owner_slot_released: None,
            actions: vec![
                SandboxLifecycleAction::Observe,
                SandboxLifecycleAction::Retire,
            ],
            retry_after_seconds: None,
        },
    );
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../tests/fixtures/lifecycle-result-failed.json"
    ))
    .unwrap();
    assert_eq!(serde_json::to_value(result).unwrap(), fixture);
}

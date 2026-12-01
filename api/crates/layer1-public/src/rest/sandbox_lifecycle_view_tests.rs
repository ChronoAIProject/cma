use super::*;
use runtime_update_tests::retained::reopen::{home, paused_with_retained_home};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::{RuntimeBinding, SandboxReviveCause};
use layer2_core::sandbox::{
    SandboxRotationIdentity, SandboxRuntimeUpdateRequest, SandboxRuntimeUpdateState, TypedFailure,
};

fn observed_sandbox() -> Sandbox {
    let mut value = stored_sandbox("sbx_capturing", "owner", SandboxStatus::Active, 4);
    value.runtime = Some(RuntimeBinding {
        boot_id: None,
        runtime_id: "runtime-capturing".into(),
        runtime_version: "runtime-image-pinned".into(),
        provision_generation: Some(1),
        bound_at: NOW.into(),
    });
    value.lifecycle.runtime_generation_high_water = 1;
    value.revision = 1;
    value
}

fn observe_operation(value: &mut Sandbox, status: SandboxStatus, kind: MajorOpKind) {
    let admitted_ms =
        i64::try_from(layer2_core::seconds_from_rfc3339(NOW).unwrap()).unwrap() * 1_000;
    value.status = status;
    value.hydrate_operation_lease(ActiveOpLease::successor(
        value.operation_lease(),
        format!("{}-fixture-operation", value.id),
        kind,
        "private-fixture-holder".into(),
        admitted_ms,
    ));
    assert!(value.operation_lease().is_some());
}

#[tokio::test]
async fn parked_runtime_result_reaches_list_and_owner_detail_without_runtime_metadata() {
    for revive in [false, true] {
        let fixture = fixture(10);
        let mut value = if revive {
            paused_sandbox("sbx_parked", "owner")
        } else {
            observed_sandbox()
        };
        value.lifecycle.runtime_update = Some(SandboxRuntimeUpdateState {
            checked_at: NOW.into(),
            observed_version: "runtime-target".into(),
            request: Some(SandboxRuntimeUpdateRequest {
                target_version: "runtime-target".into(),
                requested_at: NOW.into(),
                automatic: false,
                started_at: Some(NOW.into()),
                completed_at: None,
                failure: None,
                retained_transition: None,
            }),
        });
        if revive {
            value
                .begin_revive(SandboxReviveCause::ExplicitRequest, NOW.into())
                .unwrap();
        } else {
            let identity = SandboxRotationIdentity::capture(&value, &[]).unwrap();
            value
                .begin_image_rotation("runtime-target".into(), identity, NOW.into())
                .unwrap();
        }
        let fence = value
            .work
            .claim("fixture-worker".into(), NOW, "2026-09-05T01:00:00Z".into())
            .unwrap();
        value
            .park_failed_runtime_update(
                TypedFailure {
                    class: "terminal_validation".into(),
                    detail: "Synthetic refusal".into(),
                },
                "fixture-worker",
                fence,
                NOW.into(),
            )
            .unwrap();
        value.revision = 1;
        value.validate().unwrap();
        let basic = serde_json::to_value(crate::rest::instances_openapi_shapes::SandboxView::from(
            &value,
        ))
        .unwrap();
        assert_eq!(
            basic["lifecycle"]["result"]["code"],
            "runtime_update_parked"
        );
        assert_eq!(basic["lifecycle"]["result"]["actions"], json!(["observe"]));
        assert!(basic.get("runtime_update").is_none());
        let admin = serde_json::to_value(crate::rest::admin::sandboxes::SandboxDetailView::from(
            layer2_core::sandbox::SandboxAdminView {
                sandbox: value.clone(),
                workspaces: vec![],
                agents: vec![],
            },
        ))
        .unwrap();
        assert_eq!(admin["lifecycle"]["result"], basic["lifecycle"]["result"]);
        fixture.store.create_sandbox(value.clone()).await.unwrap();
        let (status, detail) = json_response(
            &fixture.router,
            authenticated(
                Method::GET,
                &format!("/api/v1/sandboxes/{}", value.id),
                None,
                None,
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            detail["lifecycle"]["result"]["actions"],
            json!(["observe", "retire"])
        );
        let (status, list) = json_response(
            &fixture.router,
            authenticated(Method::GET, "/api/v1/sandboxes", None, None),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let listed = list["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["id"] == value.id.to_string())
            .unwrap();
        for projected in [&basic, &detail, listed] {
            assert_eq!(projected["lifecycle"]["result"]["state"], "failed");
            assert_eq!(
                projected["lifecycle"]["result"]["code"],
                "runtime_update_parked"
            );
            assert_eq!(projected["lifecycle"]["result"]["continuing"], false);
            assert!(projected["lifecycle"]["result"]
                .get("retry_after_seconds")
                .is_none());
            assert_eq!(
                projected["lifecycle"]["result"]["operation_id"],
                basic["lifecycle"]["result"]["operation_id"]
            );
            assert_public_lifecycle(projected);
        }
        assert_eq!(
            fixture.store.get_sandbox(&value.id).await.unwrap(),
            Some(value)
        );
    }
}

fn assert_public_lifecycle(value: &Value) {
    let text = serde_json::to_string(value).unwrap();
    for forbidden in [
        "authority",
        "writer_resume_token",
        "lease",
        "holder",
        "fence",
        "runtime_id",
    ] {
        assert!(
            !text.contains(forbidden),
            "private lifecycle field {forbidden}"
        );
    }
}

#[tokio::test]
async fn retained_home_keeps_actions_available_and_hides_storage_authority() {
    let fixture = fixture(10);
    let mut value = observed_sandbox();
    value.lifecycle.home = Some(Box::new(home(&value.id)));
    fixture.store.create_sandbox(value.clone()).await.unwrap();
    let (status, body) = json_response(
        &fixture.router,
        authenticated(Method::GET, "/api/v1/sandboxes/sbx_capturing", None, None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["status"], "active");
    assert_eq!(body["lifecycle"]["pause"], json!({"allowed": true}));
    for field in ["checkpoint", "background_save", "operation"] {
        assert!(body["lifecycle"].get(field).is_none());
    }
    assert_public_lifecycle(&body);
    let text = serde_json::to_string(&body).unwrap();
    let home = value.lifecycle.home.as_ref().unwrap().attachment().unwrap();
    assert!(!text.contains(&home.request.volume_id));
    for private in ["storage_reference", "storage_generation", "capture_id"] {
        assert!(!text.contains(private));
    }
}

#[tokio::test]
async fn sandbox_list_and_detail_project_busy_lifecycle_and_refuse_competing_pause() {
    let fixture = fixture(10);
    let mut value = observed_sandbox();
    observe_operation(&mut value, SandboxStatus::Rotating, MajorOpKind::UpdateSandboxImage);
    fixture.store.create_sandbox(value.clone()).await.unwrap();
    for path in ["/api/v1/sandboxes", "/api/v1/sandboxes/sbx_capturing"] {
        let (status, body) = json_response(
            &fixture.router,
            authenticated(Method::GET, path, None, None),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let sandbox = if path.ends_with("sbx_capturing") {
            &body
        } else {
            &body["items"][0]
        };
        assert_eq!(sandbox["status"], "rotating");
        assert_eq!(sandbox["lifecycle"]["pause"]["allowed"], false);
        assert_eq!(sandbox["lifecycle"]["revive"]["allowed"], false);
        assert_eq!(
            sandbox["lifecycle"]["operation"],
            json!({"op_id":value.operation_lease().unwrap().op_id,
                "op_kind":"update_sandbox_image", "phase":"executing"})
        );
        assert_public_lifecycle(sandbox);
    }
    let (status, problem) = json_response(
        &fixture.router,
        authenticated(
            Method::POST,
            "/api/v1/sandboxes/sbx_capturing/pause",
            None,
            Some("pause-during-update"),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(problem["code"], "sandbox_not_active");
    assert_public_lifecycle(&problem);
    assert_eq!(
        fixture.store.get_sandbox(&value.id).await.unwrap(),
        Some(value)
    );
}

#[test]
fn lifecycle_projection_tracks_fencing_and_clears_settled_operation() {
    use crate::rest::instances_openapi_shapes::SandboxView;
    for (status, settled, kind, wire_kind) in [
        (SandboxStatus::Pausing, SandboxStatus::Active, MajorOpKind::PauseSandbox, "pause_sandbox"),
        (SandboxStatus::Reviving, SandboxStatus::Paused, MajorOpKind::ReviveSandbox, "revive_sandbox"),
    ] {
        let mut value = observed_sandbox();
        observe_operation(&mut value, status, kind);
        let mut lease = value.operation_lease().unwrap().clone();
        let executing = serde_json::to_value(SandboxView::from(&value)).unwrap();
        assert_eq!(
            executing["lifecycle"]["operation"],
            json!({"op_id":lease.op_id, "op_kind":wire_kind, "phase":"executing"})
        );
        assert_public_lifecycle(&executing);

        lease.phase = OpExecPhase::FencingRollback;
        value.hydrate_operation_lease(Some(lease.clone()));
        let fencing = serde_json::to_value(SandboxView::from(&value)).unwrap();
        assert_eq!(
            fencing["lifecycle"]["operation"],
            json!({"op_id":lease.op_id, "op_kind":wire_kind, "phase":"fencing_rollback"})
        );
        assert_public_lifecycle(&fencing);

        value.status = settled;
        let projection = serde_json::to_value(SandboxView::from(&value)).unwrap();
        assert!(projection["lifecycle"].get("operation").is_none());
        assert_eq!(value.operation_lease().unwrap(), &lease);
    }
}

#[tokio::test]
async fn overdue_revival_result_preserves_status_and_advertises_only_owner_retirement() {
    let fixture = fixture(10);
    let mut value = paused_with_retained_home(stored_sandbox(
        "sbx_overdue", "owner", SandboxStatus::Active, 4,
    ));
    observe_operation(&mut value, SandboxStatus::Reviving, MajorOpKind::ReviveSandbox);
    value.revision = 1;
    fixture.store.create_sandbox(value.clone()).await.unwrap();
    let (status, body) = json_response(
        &fixture.router,
        authenticated(Method::GET, "/api/v1/sandboxes/sbx_overdue", None, None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["status"], "reviving");
    assert_eq!(body["lifecycle"]["result"]["state"], "recoverable_pending");
    assert_eq!(
        body["lifecycle"]["result"]["code"],
        "lifecycle_wait_exceeded"
    );
    assert_eq!(
        body["lifecycle"]["result"]["actions"],
        json!(["observe", "retire"])
    );
    assert_public_lifecycle(&body);
    assert_eq!(
        fixture.store.get_sandbox(&value.id).await.unwrap(),
        Some(value)
    );
}

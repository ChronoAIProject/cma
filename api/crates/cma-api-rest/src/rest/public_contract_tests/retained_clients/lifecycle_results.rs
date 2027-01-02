//! Reviewed additive results; frozen release bytes and all old fields stay exact.
use super::super::{BodyKind, Corpus};
use serde_json::json;

pub(super) fn apply(release: &str, file: &str, corpus: &mut Corpus) -> usize {
    if !matches!(
        (release, file),
        (
            "93d4a199a3d36d47f5a89f9117d2bc735900bf4c",
            "previous-instances.json"
        ) | (
            "4f03c35a80322673ec00df7a3b6b9399015f5a68",
            "current-instances.json"
        )
    ) {
        return 0;
    }
    for (id, scenario, operation, method, path, status) in [
        (
            "sandbox-create",
            "instances_owner",
            "POST /api/v1/sandboxes",
            "POST",
            "/api/v1/sandboxes",
            201,
        ),
        (
            "sandbox-pause",
            "instances_lifecycle",
            "POST /api/v1/sandboxes/{id}/pause",
            "POST",
            "/api/v1/sandboxes/sbx_route/pause",
            202,
        ),
        (
            "sandbox-delete",
            "instances_owner",
            "DELETE /api/v1/sandboxes/{id}",
            "DELETE",
            "/api/v1/sandboxes/$sandbox_id",
            202,
        ),
        (
            "sandbox-limit",
            "instances_quota",
            "POST /api/v1/sandboxes",
            "POST",
            "/api/v1/sandboxes",
            429,
        ),
        (
            "workspace-delete",
            "instances_owner",
            "DELETE /api/v1/workspaces/{id}",
            "DELETE",
            "/api/v1/workspaces/$workspace_id",
            202,
        ),
    ] {
        let mut selected = corpus.cases.iter_mut().filter(|case| case.id == id);
        let case = selected.next().expect("declared retained lifecycle exists");
        assert!(selected.next().is_none());
        assert_eq!(case.scenario, scenario);
        assert_eq!(case.operation, operation);
        assert_eq!(case.request.method, method);
        assert_eq!(case.request.path, path);
        assert_eq!(case.response.status, status);
        assert_eq!(case.response.body_kind, BodyKind::Json);
        if id == "workspace-delete" {
            assert!(case
                .captures
                .insert("workspace_created".into(), "/created_at".into())
                .is_none());
            continue;
        }
        if id == "sandbox-limit" {
            let body = &mut case.response.body;
            assert_eq!(body["code"], "sandbox_limit_reached");
            assert_eq!(body["limit"], 1);
            assert_eq!(body["live"], 1);
            assert!(body.get("quota_usage").is_none());
            body["quota_usage"] = json!({
                "active": 1, "retiring_charged": 0, "retiring_released": 0
            });
            continue;
        }
        let mut expected = json!({
            "pause": {"allowed": false, "reason": "not_active"},
            "revive": {"allowed": false, "reason": "not_paused"}
        });
        if id == "sandbox-pause" {
            expected["operation"] = json!({"purpose": "pause", "phase": "capture_and_publish_checkpoint", "started_at": "2026-09-05T00:00:00Z"});
        }
        assert_eq!(case.response.body["lifecycle"], expected);
        assert!(case
            .captures
            .insert(
                format!("{}_started_at", id.replace('-', "_")),
                "/lifecycle/result/started_at".into(),
            )
            .is_none());
        if id == "sandbox-delete" {
            const RETIRE_OP_ID: &str =
                "e2abb02a513e17257a01f5fb22e4ab37a70484e5e752c6ed3c0da127164c539d";
            assert_eq!(case.response.body["status"], "retiring");
            case.response.body["lifecycle"]["operation"] = json!({
                "op_id": RETIRE_OP_ID,
                "op_kind": "retire_sandbox",
                "phase": "executing"
            });
            case.response.body["lifecycle"]["result"] = json!({
                "state": "in_progress",
                "operation_id": RETIRE_OP_ID,
                "started_at": "2026-09-05T00:00:00Z",
                "result_due_at": "2026-09-05T00:01:30Z",
                "continuing": true,
                "owner_slot_released": true,
                "actions": ["observe"],
                "retry_after_seconds": 5
            });
            assert!(case
                .captures
                .insert(
                    "retire_due".into(),
                    "/lifecycle/result/result_due_at".into()
                )
                .is_none());
            assert!(case
                .captures
                .insert(
                    "retire_operation_id".into(),
                    "/lifecycle/result/operation_id".into()
                )
                .is_none());
            // Retirement reads the same creation and activity times captured on create.
            for (name, pointer) in [
                ("sandbox_activity", "/last_activity_at"),
                ("sandbox_created", "/created_at"),
            ] {
                assert!(case.captures.insert(name.into(), pointer.into()).is_none());
            }
            continue;
        }
        let (op_id, op_kind) = if id == "sandbox-create" {
            ("create:$sandbox_id", "provision_sandbox")
        } else {
            ("sbx_route:revision:1", "pause_sandbox")
        };
        case.response.body["lifecycle"]["operation"] = json!({
            "op_id": op_id, "op_kind": op_kind, "phase": "executing"
        });
        case.response.body["lifecycle"]["result"] = json!({
            "state": "in_progress",
            "operation_id": op_id,
            "started_at": "2026-09-05T00:00:00Z",
            "result_due_at": "2026-09-05T00:01:30Z",
            "continuing": true, "actions": ["observe"], "retry_after_seconds": 5
        });
        assert!(case
            .captures
            .insert(
                "lifecycle_due".into(),
                "/lifecycle/result/result_due_at".into()
            )
            .is_none());
    }
    5
}

#[test]
fn retained_addition_preserves_all_frozen_fields_and_refuses_changed_lifecycle() {
    for (release, file) in [
        (
            "93d4a199a3d36d47f5a89f9117d2bc735900bf4c",
            "previous-instances.json",
        ),
        (
            "4f03c35a80322673ec00df7a3b6b9399015f5a68",
            "current-instances.json",
        ),
    ] {
        let bytes = std::fs::read(super::directory().join(file)).unwrap();
        let original: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let mut corpus: Corpus = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(apply(release, file, &mut corpus), 5);
        for case in &mut corpus.cases {
            if case.id == "workspace-delete" {
                case.captures.remove("workspace_created").unwrap();
            }
            if matches!(
                case.id.as_str(),
                "sandbox-create" | "sandbox-pause" | "sandbox-delete"
            ) {
                let lifecycle = case.response.body["lifecycle"].as_object_mut().unwrap();
                lifecycle.remove("result").unwrap();
                lifecycle.remove("operation").unwrap();
                case.captures
                    .remove(&format!("{}_started_at", case.id.replace('-', "_")))
                    .unwrap();
                if case.id == "sandbox-delete" {
                    case.captures.remove("retire_due").unwrap();
                    case.captures.remove("retire_operation_id").unwrap();
                    case.captures.remove("sandbox_activity").unwrap();
                    case.captures.remove("sandbox_created").unwrap();
                } else {
                    if case.id == "sandbox-pause" {
                        lifecycle.insert(
                            "operation".into(),
                            json!({"purpose": "pause", "phase": "capture_and_publish_checkpoint", "started_at": "2026-09-05T00:00:00Z"}),
                        );
                    }
                    case.captures.remove("lifecycle_due").unwrap();
                }
            }
            if case.id == "sandbox-limit" {
                case.response
                    .body
                    .as_object_mut()
                    .unwrap()
                    .remove("quota_usage")
                    .unwrap();
            }
        }
        assert_eq!(serde_json::to_value(&corpus).unwrap(), original);
        corpus
            .cases
            .iter_mut()
            .find(|case| case.id == "sandbox-pause")
            .unwrap()
            .response
            .body["lifecycle"]["pause"]["allowed"] = true.into();
        assert!(
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| apply(
                release,
                file,
                &mut corpus
            )))
            .is_err()
        );
    }
}

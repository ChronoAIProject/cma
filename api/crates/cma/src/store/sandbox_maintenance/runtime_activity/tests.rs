use super::*;
use crate::store::sandbox_maintenance::mongo_integration_tests::active_sandbox;
use crate::store::sandboxes::sandbox_document;
use mongodb::bson::Bson;

#[test]
fn projected_authority_preserves_absence_and_refuses_inconsistent_envelopes() {
    let sandbox = active_sandbox("sbx_projection");
    let mut root = sandbox_document(&sandbox, 0).unwrap();
    root.insert("work_pending", false);
    let first = records::aggregate(&root, &sandbox.id, false).unwrap();
    assert!(!first.active);
    assert_eq!(first.counters[&RuntimeActivityCounter::Desktop], None);
    let mut changed = root.clone();
    changed.insert("desktop_activity_fence", 0_i64);
    let zero = records::aggregate(&changed, &sandbox.id, false).unwrap();
    assert_ne!(first, zero);
    assert_eq!(zero.counters[&RuntimeActivityCounter::Desktop], Some(0));
    let mut pending = root.clone();
    pending.insert("work_pending", true);
    assert!(
        records::aggregate(&pending, &sandbox.id, false)
            .unwrap()
            .active
    );
    for (key, value) in [
        ("revision", Bson::Int64(2)),
        ("work_pending", Bson::Null),
        (
            "work_lease_expires_at",
            Bson::String("2026-11-15T00:00:00Z".into()),
        ),
        ("document_schema_version", Bson::Int64(99)),
        ("desktop_activity_fence", Bson::Int64(-1)),
    ] {
        let mut invalid = root.clone();
        invalid.insert(key, value);
        assert!(
            records::aggregate(&invalid, &sandbox.id, false).is_err(),
            "{key}"
        );
    }
}

#[test]
fn active_sandbox_is_quiet_only_after_exact_update_settlement_and_no_pending_work() {
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};

    let sandbox = active_sandbox("sbx_parked_projection");
    let mut root = sandbox_document(&sandbox, 0).unwrap();
    let mut lease = ActiveOpLease::successor(
        None,
        "fixture-image-update".into(),
        MajorOpKind::UpdateSandboxImage,
        "fixture-member".into(),
        1_000,
    )
    .unwrap();
    lease.phase = OpExecPhase::FencingRollback;
    let fence = i64::try_from(lease.op_fence).unwrap();
    let origin = i64::try_from(lease.originating_fence()).unwrap();
    root.insert("work_pending", false);
    assert_eq!(root.get_str("status").unwrap(), "active");
    root.insert(
        "op_lease",
        mongodb::bson::serialize_to_bson(&lease).unwrap(),
    );
    root.insert(
        "op_committed_phase",
        mongodb::bson::serialize_to_bson(&lease.phase).unwrap(),
    );
    root.insert("op_terminal_result", doc! {"op_fence": fence});
    root.insert(
        "op_image_update_target",
        doc! {"operation_id": &lease.op_id, "origin_fence": origin, "target_image": "image-next"},
    );
    root.insert(
        "op_image_update_result",
        doc! {"origin_fence": origin, "target_image": "image-next", "rollback": true},
    );
    assert!(
        !records::aggregate(&root, &sandbox.id, false)
            .unwrap()
            .active
    );

    let mut changed = root.clone();
    changed
        .get_document_mut("op_image_update_target")
        .unwrap()
        .insert("target_image", "other");
    assert!(
        records::aggregate(&changed, &sandbox.id, false)
            .unwrap()
            .active
    );

    let mut changed = root.clone();
    changed.remove("op_image_update_result");
    assert!(
        records::aggregate(&changed, &sandbox.id, false)
            .unwrap()
            .active
    );

    let mut changed = root.clone();
    changed
        .get_document_mut("op_terminal_result")
        .unwrap()
        .insert("op_fence", fence + 1);
    assert!(
        records::aggregate(&changed, &sandbox.id, false)
            .unwrap()
            .active
    );

    let mut changed = root.clone();
    let mut executing = lease;
    executing.phase = OpExecPhase::Executing;
    changed.insert(
        "op_lease",
        mongodb::bson::serialize_to_bson(&executing).unwrap(),
    );
    assert!(
        records::aggregate(&changed, &sandbox.id, false)
            .unwrap()
            .active
    );

    root.insert("work_pending", true);
    assert!(
        records::aggregate(&root, &sandbox.id, false)
            .unwrap()
            .active
    );
}

#[test]
fn observation_projections_never_select_prompt_or_credential_payloads() {
    for projection in [
        projection::sandbox(),
        projection::workspace(),
        projection::agent(),
        projection::command(),
        projection::log_tail(),
        projection::head(),
        crate::store::sandbox_maintenance::evidence::sessions::projection(),
    ] {
        for key in projection.keys() {
            assert_ne!(key, "record");
            assert_ne!(key, "owner");
            assert!(
                !key.contains("prompt")
                    && !key.contains("credential")
                    && !key.contains("payload")
                    && !key.contains("title"),
                "{key}"
            );
        }
    }
    assert!(!projection::agent().contains_key("record.conversation.queued_messages"));
    assert!(!projection::log_tail().contains_key("record.kind"));
    assert!(projection::workspace().contains_key("record.ready_at"));
}

#[test]
fn terminal_command_dispatch_is_history_but_lease_or_pending_status_is_active() {
    let base = doc! {"_id":"cmd_history", "document_schema_version":1_i64,
    "agent_id":"agt_history", "agent_order":1_i64, "revision":1_i64,
    "status":"completed", "record":{"revision":1_i64, "status":"completed",
        "receipt":{"envelope":{"command_id":"cmd_history", "agent_id":"agt_history"}, "agent_order":1_i64},
        "work":{"dispatch":{"delivery":"execution_observed"}}}};
    assert!(!records::command(&base).unwrap().active);
    for status in ["queued", "in_progress", "waiting_action"] {
        let mut row = base.clone();
        row.insert("status", status);
        row.get_document_mut("record")
            .unwrap()
            .insert("status", status);
        assert!(records::command(&row).unwrap().active);
    }
    let mut lease = base.clone();
    lease
        .get_document_mut("record")
        .unwrap()
        .get_document_mut("work")
        .unwrap()
        .insert("lease", doc! {"holder":"fixture"});
    assert!(records::command(&lease).unwrap().active);
    let mut invalid = base;
    invalid
        .get_document_mut("record")
        .unwrap()
        .insert("status", "queued");
    assert!(records::command(&invalid).is_err());
}

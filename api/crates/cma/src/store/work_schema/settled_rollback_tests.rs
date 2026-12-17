use super::hydrate_sandbox_operation;
use crate::sandbox::native_retire::original_native_runtime_id;
use crate::store::sandbox_mongo_integration_tests::{native_home_fixture::native_home, sandbox};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::{
    RuntimeBinding, Sandbox, SandboxRuntimeUpdateRequest, SandboxRuntimeUpdateState, SandboxStatus,
    TypedFailure,
};
use mongodb::bson::{self, doc, Bson, Document};

const AT_MS: i64 = 1_757_030_400_000;

fn original_image() -> String {
    format!("registry.example/runtime@sha256:{}", "a".repeat(64))
}

fn target_image() -> String {
    format!("registry.example/runtime@sha256:{}", "b".repeat(64))
}

fn cand13_2_stuck_row(paused: bool) -> (Sandbox, Document, ActiveOpLease) {
    let mut sb = sandbox("sbx_cand13_2_stuck");
    let home = native_home(&sb.id);
    let runtime_id = original_native_runtime_id(&home).unwrap();
    let boot = (!paused).then(|| "c".repeat(32));
    let binding = RuntimeBinding {
        boot_id: boot.clone(),
        runtime_id: runtime_id.clone(),
        runtime_version: original_image(),
        provision_generation: Some(3),
        bound_at: sb.created_at.clone(),
    };
    sb.lifecycle.home = Some(Box::new(home));
    sb.lifecycle.runtime_generation_high_water = 3;
    if paused {
        sb.status = SandboxStatus::Paused;
        sb.runtime = None;
        sb.lifecycle.suspended_runtime = Some(Box::new(binding));
    } else {
        sb.status = SandboxStatus::Active;
        sb.runtime = Some(binding);
    }
    sb.lifecycle.runtime_update = Some(SandboxRuntimeUpdateState {
        checked_at: sb.created_at.clone(),
        observed_version: original_image(),
        request: Some(SandboxRuntimeUpdateRequest {
            target_version: target_image(),
            requested_at: sb.created_at.clone(),
            automatic: false,
            started_at: Some(sb.created_at.clone()),
            completed_at: None,
            failed_at: None,
            failure: Some(TypedFailure {
                class: "terminal_validation".into(),
                detail: "the runtime image update was refused".into(),
            }),
            retained_transition: None,
        }),
    });
    let mut lease = ActiveOpLease::successor(
        None,
        "op-update-1".into(),
        MajorOpKind::UpdateSandboxImage,
        "member-a".into(),
        AT_MS,
    )
    .unwrap();
    lease.phase = OpExecPhase::FencingRollback;
    let boot_bson = match boot {
        Some(value) => Bson::String(value),
        None => Bson::Null,
    };
    let document = doc! {
        "op_lease": bson::serialize_to_document(&lease).unwrap(),
        "op_committed_phase": "fencing_rollback",
        "op_terminal_result": { "op_fence": 1_i64, "sha256": "d".repeat(64) },
        "op_image_update_target": {
            "operation_id": &lease.op_id,
            "origin_fence": 1_i64,
            "target_image": target_image(),
        },
        "op_image_update_result": {
            "request_id": "req-update-1",
            "operation_id": &lease.op_id,
            "write_fence": 1_i64,
            "origin_fence": 1_i64,
            "target_image": target_image(),
            "original_image": original_image(),
            "actual_image": original_image(),
            "runtime_id": runtime_id,
            "boot_id": boot_bson,
            "generation": 3_i64,
            "target_deadline_at_ms": lease.deadline_at_ms,
            "rollback_deadline_at_ms": lease.deadline_at_ms + 60_000,
            "rollback": true,
            "receipt_sha256": "e".repeat(64),
        },
    };
    (sb, document, lease)
}

#[test]
fn hydrates_settled_rollback_for_cand13_2_stuck_rows_right_after_rollback() {
    for paused in [false, true] {
        let (mut sb, document, _) = cand13_2_stuck_row(paused);
        hydrate_sandbox_operation(&mut sb, &document).unwrap();
        assert!(sb.lifecycle.settled_rollback_update, "paused={paused}");
        assert!(sb.runtime_update_request_is_settled(), "paused={paused}");
        assert!(
            sb.open_runtime_update_request().is_none(),
            "paused={paused}"
        );
    }
}

#[test]
fn hydrates_settled_rollback_after_intervening_pause_and_revive() {
    let (mut paused_sb, mut paused_doc, update_lease) = cand13_2_stuck_row(false);
    let pause_lease = ActiveOpLease::successor(
        Some(&update_lease),
        "op-pause-2".into(),
        MajorOpKind::PauseSandbox,
        "member-a".into(),
        AT_MS + 10_000,
    )
    .unwrap();
    paused_sb.status = SandboxStatus::Paused;
    paused_sb.lifecycle.suspended_runtime = paused_sb.runtime.take().map(Box::new);
    paused_doc.insert(
        "op_lease",
        bson::serialize_to_document(&pause_lease).unwrap(),
    );
    paused_doc.insert("op_committed_phase", "executing");
    paused_doc.insert(
        "op_terminal_result",
        doc! { "op_fence": i64::try_from(pause_lease.op_fence).unwrap(), "sha256": "f".repeat(64) },
    );
    hydrate_sandbox_operation(&mut paused_sb, &paused_doc).unwrap();
    assert!(paused_sb.lifecycle.settled_rollback_update);
    assert!(paused_sb.runtime_update_request_is_settled());

    let revive_lease = ActiveOpLease::successor(
        Some(&pause_lease),
        "op-revive-3".into(),
        MajorOpKind::ReviveSandbox,
        "member-b".into(),
        AT_MS + 20_000,
    )
    .unwrap();
    let mut revived_sb = paused_sb.clone();
    let mut revived_runtime = revived_sb.lifecycle.suspended_runtime.take().unwrap();
    revived_runtime.boot_id = Some("9".repeat(32));
    revived_runtime.provision_generation = Some(4);
    revived_sb.runtime = Some(*revived_runtime);
    revived_sb.status = SandboxStatus::Active;
    revived_sb.lifecycle.runtime_generation_high_water = 4;
    let mut revived_doc = paused_doc;
    revived_doc.insert(
        "op_lease",
        bson::serialize_to_document(&revive_lease).unwrap(),
    );
    revived_doc.insert(
        "op_terminal_result",
        doc! { "op_fence": i64::try_from(revive_lease.op_fence).unwrap(), "sha256": "1".repeat(64) },
    );
    hydrate_sandbox_operation(&mut revived_sb, &revived_doc).unwrap();
    assert!(revived_sb.lifecycle.settled_rollback_update);
    assert!(revived_sb.runtime_update_request_is_settled());
}

#[test]
fn fails_closed_on_missing_or_mismatched_cand13_2_receipt_fields() {
    type Case = (
        &'static str,
        fn(&mut Sandbox, &mut Document, &ActiveOpLease),
    );
    let cases: [Case; 27] = [
        ("rotating_status", |sb, _, _| {
            sb.status = SandboxStatus::Rotating
        }),
        ("pending_followup", |_, doc, _| {
            doc.insert("pending_followup_update", target_image());
        }),
        ("already_has_failed_at", |sb, _, _| {
            sb.lifecycle
                .runtime_update
                .as_mut()
                .unwrap()
                .request
                .as_mut()
                .unwrap()
                .failed_at = Some(sb.created_at.clone());
        }),
        ("missing_failure", |sb, _, _| {
            sb.lifecycle
                .runtime_update
                .as_mut()
                .unwrap()
                .request
                .as_mut()
                .unwrap()
                .failure = None;
        }),
        ("missing_started_at", |sb, _, _| {
            sb.lifecycle
                .runtime_update
                .as_mut()
                .unwrap()
                .request
                .as_mut()
                .unwrap()
                .started_at = None;
        }),
        ("missing_result_doc", |_, doc, _| {
            doc.remove("op_image_update_result");
        }),
        ("rollback_false", |_, doc, _| {
            doc.get_document_mut("op_image_update_result")
                .unwrap()
                .insert("rollback", false);
        }),
        ("empty_request_id", |_, doc, _| {
            doc.get_document_mut("op_image_update_result")
                .unwrap()
                .insert("request_id", "");
        }),
        ("empty_operation_id", |_, doc, _| {
            doc.get_document_mut("op_image_update_result")
                .unwrap()
                .insert("operation_id", "");
        }),
        ("invalid_receipt_sha256", |_, doc, _| {
            doc.get_document_mut("op_image_update_result")
                .unwrap()
                .insert("receipt_sha256", "E".repeat(64));
        }),
        ("missing_rollback_deadline", |_, doc, _| {
            doc.get_document_mut("op_image_update_result")
                .unwrap()
                .insert("rollback_deadline_at_ms", Bson::Null);
        }),
        ("non_int_target_deadline", |_, doc, _| {
            doc.get_document_mut("op_image_update_result")
                .unwrap()
                .insert("target_deadline_at_ms", "123");
        }),
        ("zero_write_fence", |_, doc, _| {
            doc.get_document_mut("op_image_update_result")
                .unwrap()
                .insert("write_fence", 0_i64);
        }),
        ("origin_exceeds_write_fence", |_, doc, _| {
            doc.get_document_mut("op_image_update_result")
                .unwrap()
                .insert("origin_fence", 2_i64);
        }),
        ("zero_generation", |_, doc, _| {
            doc.get_document_mut("op_image_update_result")
                .unwrap()
                .insert("generation", 0_i64);
        }),
        ("target_image_mismatch", |_, doc, _| {
            doc.get_document_mut("op_image_update_result")
                .unwrap()
                .insert("target_image", original_image());
        }),
        ("actual_image_mismatch", |_, doc, _| {
            doc.get_document_mut("op_image_update_result")
                .unwrap()
                .insert("actual_image", target_image());
        }),
        ("runtime_id_mismatch", |_, doc, _| {
            doc.get_document_mut("op_image_update_result")
                .unwrap()
                .insert("runtime_id", "foreign-runtime");
        }),
        ("missing_target_doc", |_, doc, _| {
            doc.remove("op_image_update_target");
        }),
        ("target_op_id_mismatch", |_, doc, _| {
            doc.get_document_mut("op_image_update_target")
                .unwrap()
                .insert("operation_id", "other-op");
        }),
        ("terminal_receipt_fence_mismatch", |_, doc, _| {
            doc.insert(
                "op_terminal_result",
                doc! { "op_fence": 99_i64, "sha256": "d".repeat(64) },
            );
        }),
        ("committed_phase_mismatch", |_, doc, _| {
            doc.insert("op_committed_phase", "executing");
        }),
        ("update_lease_wrong_phase", |_, doc, lease| {
            let mut wrong = lease.clone();
            wrong.phase = OpExecPhase::Executing;
            doc.insert("op_lease", bson::serialize_to_document(&wrong).unwrap());
        }),
        ("update_boot_id_mismatch", |_, doc, _| {
            doc.get_document_mut("op_image_update_result")
                .unwrap()
                .insert("boot_id", "9".repeat(32));
        }),
        ("update_generation_mismatch", |sb, _, _| {
            sb.lifecycle.runtime_generation_high_water = 4;
        }),
        ("intervening_lease_fence_not_greater", |_, doc, lease| {
            let mut pause = lease.clone();
            pause.op_kind = MajorOpKind::PauseSandbox;
            pause.phase = OpExecPhase::Executing;
            doc.insert("op_lease", bson::serialize_to_document(&pause).unwrap());
            doc.insert("op_committed_phase", "executing");
        }),
        (
            "intervening_generation_exceeds_high_water",
            |sb, doc, lease| {
                let pause = ActiveOpLease::successor(
                    Some(lease),
                    "op-pause-2".into(),
                    MajorOpKind::PauseSandbox,
                    "member-a".into(),
                    AT_MS + 10_000,
                )
                .unwrap();
                sb.lifecycle.runtime_generation_high_water = 2;
                doc.insert("op_lease", bson::serialize_to_document(&pause).unwrap());
                doc.insert("op_committed_phase", "executing");
                doc.insert(
                    "op_terminal_result",
                    doc! { "op_fence": 2_i64, "sha256": "d".repeat(64) },
                );
            },
        ),
    ];

    for (name, mutate) in cases {
        let (mut sb, mut doc, lease) = cand13_2_stuck_row(false);
        mutate(&mut sb, &mut doc, &lease);
        hydrate_sandbox_operation(&mut sb, &doc).unwrap();
        assert!(
            !sb.lifecycle.settled_rollback_update,
            "expected fail-closed false for case: {name}"
        );
    }
}

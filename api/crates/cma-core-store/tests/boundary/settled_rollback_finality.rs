use cma_core_store::work_schema::settled_rollback::{
    finality::{lease_confirms_rollback, sandbox_eligible, RollbackFinality},
    is_settled_rollback_update,
    rules::ReceiptBounds,
};
use cma_sandbox_domain::lease::{ActiveOpLease, LeaseObservation, MajorOpKind};
use cma_sandbox_domain::status::SandboxStatus;
use cma_sandbox_domain::OpExecPhase;
use layer2_core::ids::{SandboxId, SandboxProfileId, SubjectId};
use layer2_core::profiles::{
    AgentProvider, ModelAccess, SandboxProfileContent, SandboxProfileSnapshot,
};
use layer2_core::sandbox::{
    RuntimeBinding, Sandbox, SandboxCredentialState, SandboxLimits, SandboxOrigin,
    SandboxRuntimeUpdateRequest, SandboxRuntimeUpdateState, SandboxSignInState, SandboxWorkState,
    TypedFailure,
};
use mongodb::bson::{doc, Bson};

#[test]
fn rollback_only_starts_from_quiescent_active_or_paused_state() {
    assert!(sandbox_eligible(SandboxStatus::Active, false, false));
    assert!(sandbox_eligible(SandboxStatus::Paused, false, false));
    assert!(!sandbox_eligible(SandboxStatus::Rotating, false, false));
    assert!(!sandbox_eligible(SandboxStatus::Active, true, false));
    assert!(!sandbox_eligible(SandboxStatus::Paused, false, true));
}

#[test]
fn rollback_requires_the_original_attempt_or_a_strictly_later_lease() {
    let current = LeaseObservation {
        id: "update-1",
        kind: MajorOpKind::UpdateSandboxImage,
        fence: 8,
        owner: "member-1",
        until_ms: 110,
        deadline_ms: 190,
        phase: OpExecPhase::FencingRollback,
        origin: 7,
    };
    let result = RollbackFinality {
        operation: "update-1",
        committed_phase: "fencing_rollback",
        boot_id: Some(None),
        bounds: ReceiptBounds {
            target_deadline_at_ms: 190,
            write_fence: 8,
            origin_fence: 7,
            generation: 4,
        },
    };
    assert!(lease_confirms_rollback(&current, result, Some(8), None, 4));
    assert!(!lease_confirms_rollback(
        &current,
        result,
        Some(8),
        Some("foreign"),
        4
    ));
    assert!(!lease_confirms_rollback(&current, result, Some(8), None, 5));
    assert!(!lease_confirms_rollback(
        &current,
        result,
        Some(-1),
        None,
        4
    ));

    let later = LeaseObservation {
        id: "revive-1",
        kind: MajorOpKind::ReviveSandbox,
        fence: 9,
        owner: "member-2",
        until_ms: 220,
        deadline_ms: 300,
        phase: OpExecPhase::Executing,
        origin: 9,
    };
    let history = RollbackFinality {
        committed_phase: "executing",
        ..result
    };
    assert!(lease_confirms_rollback(
        &later,
        history,
        Some(9),
        Some("new-boot"),
        4
    ));
    assert!(lease_confirms_rollback(
        &later,
        history,
        Some(9),
        Some("new-boot"),
        5
    ));
    assert!(!lease_confirms_rollback(
        &later,
        history,
        Some(8),
        Some("new-boot"),
        5
    ));
    assert!(!lease_confirms_rollback(
        &later,
        history,
        Some(9),
        Some("new-boot"),
        3
    ));
    let reused_fence = LeaseObservation { fence: 8, ..later };
    assert!(!lease_confirms_rollback(
        &reused_fence,
        history,
        Some(8),
        Some("new-boot"),
        5
    ));
}

#[test]
fn stored_rollback_receipt_binds_the_runtime_and_lease() {
    const AT: &str = "2026-09-05T00:00:00Z";
    let mut sandbox = Sandbox {
        id: SandboxId("sbx_rollback".into()),
        owner: SubjectId("owner".into()),
        name: "test rollback".into(),
        origin: SandboxOrigin::Manual,
        profile: SandboxProfileSnapshot {
            id: SandboxProfileId("sbp_test".into()),
            revision: 1,
            digest: "a".repeat(64),
            always_on: None,
            content: SandboxProfileContent {
                runtime_image: None,
                cpu_millis: 1000,
                memory_mib: 2048,
                service_scopes: Vec::new(),
                agent_provider: AgentProvider::default(),
                model_access: ModelAccess::ChronoaiManaged,
                max_workspaces: 4,
                max_agents_per_workspace: 4,
                workspace_profiles: Vec::new(),
                software_install_commands: Vec::new(),
                environment_variables: Vec::new(),
            },
        },
        status: SandboxStatus::Active,
        failure: None,
        runtime: Some(RuntimeBinding {
            boot_id: Some("boot-1".into()),
            runtime_id: "runtime-1".into(),
            runtime_version: "old-image".into(),
            provision_generation: Some(2),
            bound_at: AT.into(),
        }),
        credential: SandboxCredentialState {
            source: Default::default(),
            service_grants: Vec::new(),
            service_scope: None,
            reaches: Vec::new(),
            key_generation: 1,
            delivered: false,
            current: None,
            pending: None,
            revoke_debt: Vec::new(),
            sign_in: SandboxSignInState::NotRequired,
        },
        work: SandboxWorkState::settled(AT.into()),
        limits: SandboxLimits {
            max_workspaces: 4,
            max_agents_per_workspace: 4,
        },
        lifecycle: Default::default(),
        last_activity_at: AT.into(),
        created_at: AT.into(),
        updated_at: AT.into(),
        retired_at: None,
        purge_after: None,
        revision: 1,
    };
    sandbox.lifecycle.runtime_generation_high_water = 2;
    sandbox.lifecycle.runtime_update = Some(SandboxRuntimeUpdateState {
        checked_at: AT.into(),
        observed_version: "old-image".into(),
        request: Some(SandboxRuntimeUpdateRequest {
            target_version: "new-image".into(),
            requested_at: AT.into(),
            automatic: false,
            started_at: Some(AT.into()),
            completed_at: None,
            failed_at: None,
            failure: Some(TypedFailure {
                class: "refused".into(),
                detail: "test failure".into(),
            }),
            retained_transition: None,
        }),
    });
    let mut lease = ActiveOpLease::successor(
        None,
        "update-1".into(),
        MajorOpKind::UpdateSandboxImage,
        "member-1".into(),
        100,
    )
    .unwrap();
    lease.phase = OpExecPhase::FencingRollback;
    let deadline = lease.deadline_at_ms;
    sandbox.hydrate_operation_lease(Some(lease));

    let row = doc! {
        "op_committed_phase": "fencing_rollback",
        "op_terminal_result": { "op_fence": 1_i32, "sha256": "c".repeat(64) },
        "op_image_update_target": {
            "operation_id": "update-1", "origin_fence": 1_i64, "target_image": "new-image",
        },
        "op_image_update_result": {
            "request_id": "request-1", "operation_id": "update-1", "rollback": true,
            "receipt_sha256": "d".repeat(64),
            "write_fence": 1_i32, "origin_fence": 1_i64, "generation": 2_i32,
            "target_deadline_at_ms": deadline, "rollback_deadline_at_ms": deadline + 1000,
            "target_image": "new-image", "original_image": "old-image", "actual_image": "old-image",
            "runtime_id": "runtime-1", "boot_id": "boot-1",
        },
    };
    assert!(is_settled_rollback_update(&sandbox, &row).unwrap());
    for (field, changed) in [
        ("write_fence", Bson::Int32(-1)),
        ("actual_image", Bson::String("new-image".into())),
        ("boot_id", Bson::Boolean(true)),
        ("receipt_sha256", Bson::String("D".repeat(64))),
    ] {
        let mut bad = row.clone();
        bad.get_document_mut("op_image_update_result")
            .unwrap()
            .insert(field, changed);
        assert!(
            !is_settled_rollback_update(&sandbox, &bad).unwrap(),
            "{field}"
        );
    }
}

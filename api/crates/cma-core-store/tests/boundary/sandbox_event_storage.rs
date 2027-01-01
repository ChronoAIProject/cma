use cma_core_store::sandbox_storage::{
    event_records::{credential_event, event_document, read_event, renewal_marker},
    event_rules::{sandbox_retry_cursor, CredentialEvent, RenewalMarker},
};
use layer2_core::sandbox::{SandboxEvent, SandboxEventKind, SandboxStoreError};
use layer2_core::SandboxId;
use mongodb::bson::{doc, Bson, Document};
use serde_json::json;

#[test]
fn sandbox_event_bson_requires_exact_identity_and_signed_sequence() {
    let event = SandboxEvent {
        sandbox_id: SandboxId("sbx_example".into()),
        seq: 1,
        appended_at: "2026-01-01T00:00:00Z".into(),
        kind: SandboxEventKind::Created,
    };
    let original = event_document(&event).unwrap();
    assert_eq!(
        original.get_str("_id").unwrap(),
        "sbx_example:00000000000000000001"
    );
    assert_eq!(original.get_i64("seq").unwrap(), 1);
    assert_eq!(read_event(&original), Ok(event));
    for (field, other) in [
        ("_id", Bson::String("sbx_other:00000000000000000001".into())),
        ("sandbox_id", Bson::String("sbx_other".into())),
        ("seq", Bson::Int32(1)),
    ] {
        let mut stored = original.clone();
        stored.insert(field, other);
        assert_eq!(
            read_event(&stored),
            Err(SandboxStoreError::Corrupt(
                "sandbox event query fields disagree with its record".into()
            )),
        );
    }
}

#[test]
fn a_required_renewal_approval_is_stored_as_a_marked_credential_change() {
    let event = |kind| SandboxEvent {
        sandbox_id: SandboxId("sbx_example".into()),
        seq: 2,
        appended_at: "2026-01-01T00:00:00Z".into(),
        kind,
    };
    let required = event(SandboxEventKind::CredentialRenewalApprovalRequired { key_generation: 3 });
    let changed = event(SandboxEventKind::CredentialChanged { key_generation: 3 });
    let plain = event_document(&changed).unwrap();
    let marked = event_document(&required).unwrap();
    assert!(!plain.contains_key("credential_renewal_requires_approval"));
    let mut expected = plain.clone();
    expected.insert("credential_renewal_requires_approval", true);
    assert_eq!(marked, expected);
    assert_eq!(read_event(&plain), Ok(changed));
    assert_eq!(read_event(&marked), Ok(required));

    let corrupt = |detail: &str| Err(SandboxStoreError::Corrupt(detail.into()));
    for marker in [Bson::Boolean(false), Bson::Null, Bson::Int32(1)] {
        let mut stored = plain.clone();
        stored.insert("credential_renewal_requires_approval", marker.clone());
        assert_eq!(
            read_event(&stored),
            corrupt("invalid credential renewal marker")
        );
        // The wrong event is named first.
        let mut other = event_document(&event(SandboxEventKind::Created)).unwrap();
        other.insert("credential_renewal_requires_approval", marker);
        assert_eq!(
            read_event(&other),
            corrupt("invalid credential renewal event")
        );
    }
}

#[test]
fn credential_renewal_event_preserves_the_legacy_record_and_checks_its_marker() {
    let legacy = SandboxEvent {
        sandbox_id: SandboxId("sbx_example".into()),
        seq: 1,
        appended_at: "2026-01-01T00:00:00Z".into(),
        kind: SandboxEventKind::CredentialChanged { key_generation: 7 },
    };
    let renewal = SandboxEvent {
        kind: SandboxEventKind::CredentialRenewalApprovalRequired { key_generation: 7 },
        ..legacy.clone()
    };
    let legacy_document = event_document(&legacy).unwrap();
    let mut stored = event_document(&renewal).unwrap();
    assert!(stored
        .get_bool("credential_renewal_requires_approval")
        .unwrap());
    assert_eq!(read_event(&stored), Ok(renewal));
    stored.remove("credential_renewal_requires_approval");
    assert_eq!(stored, legacy_document);
    assert_eq!(read_event(&stored), Ok(legacy));

    stored.insert("credential_renewal_requires_approval", false);
    assert_eq!(
        read_event(&stored),
        Err(SandboxStoreError::Corrupt(
            "invalid credential renewal marker".into(),
        )),
    );
    let wrong_kind = SandboxEvent {
        sandbox_id: SandboxId("sbx_example".into()),
        seq: 1,
        appended_at: "2026-01-01T00:00:00Z".into(),
        kind: SandboxEventKind::Created,
    };
    let mut wrong_record = event_document(&wrong_kind).unwrap();
    wrong_record.insert("credential_renewal_requires_approval", true);
    assert_eq!(
        read_event(&wrong_record),
        Err(SandboxStoreError::Corrupt(
            "invalid credential renewal event".into(),
        )),
    );
}

/// Every event type. A new type does not compile here until it has a name and a case below.
fn event_name(kind: &SandboxEventKind) -> &'static str {
    match kind {
        SandboxEventKind::Created => "created",
        SandboxEventKind::StatusChanged { .. } => "status_changed",
        SandboxEventKind::WorkspaceCreated { .. } => "workspace_created",
        SandboxEventKind::WorkspaceReady { .. } => "workspace_ready",
        SandboxEventKind::WorkspaceFailed { .. } => "workspace_failed",
        SandboxEventKind::WorkspaceRemoved { .. } => "workspace_removed",
        SandboxEventKind::WorktreeCreated { .. } => "worktree_created",
        SandboxEventKind::WorktreeRemoved { .. } => "worktree_removed",
        SandboxEventKind::AgentCreated { .. } => "agent_created",
        SandboxEventKind::AgentStatusChanged { .. } => "agent_status_changed",
        SandboxEventKind::AgentDeleted { .. } => "agent_deleted",
        SandboxEventKind::CredentialChanged { .. } => "credential_changed",
        SandboxEventKind::CredentialRenewalApprovalRequired { .. } => {
            "credential_renewal_approval_required"
        }
        SandboxEventKind::ServiceAccessGranted { .. } => "service_access_granted",
        SandboxEventKind::ServiceAccessRevised { .. } => "service_access_revised",
        SandboxEventKind::RuntimeRecoveryAdmitted { .. } => "runtime_recovery_admitted",
        SandboxEventKind::RuntimeRecoveryQuiesced { .. } => "runtime_recovery_quiesced",
        SandboxEventKind::PauseCancellationRequested { .. } => "pause_cancellation_requested",
        SandboxEventKind::RecoveryPauseCancelled { .. } => "recovery_pause_cancelled",
        SandboxEventKind::Revived => "revived",
        SandboxEventKind::HomeRestored { .. } => "home_restored",
        SandboxEventKind::Rotated { .. } => "rotated",
        SandboxEventKind::Failed { .. } => "failed",
        SandboxEventKind::Historical(_) => "historical",
    }
}

#[test]
fn every_event_kind_keeps_its_own_credential_name() {
    let failure = json!({"class": "example", "detail": "example"});
    let at = "2026-01-01T00:00:00Z";
    let other = [
        json!({"type": "created"}),
        json!({"type": "status_changed", "from": "active", "to": "pausing"}),
        json!({"type": "workspace_created", "workspace_id": "wsp_a"}),
        json!({"type": "workspace_ready", "workspace_id": "wsp_a", "resolved_commit": "abc"}),
        json!({"type": "workspace_failed", "workspace_id": "wsp_a", "failure": failure}),
        json!({"type": "workspace_removed", "workspace_id": "wsp_a"}),
        json!({"type": "worktree_created", "workspace_id": "wsp_a", "worktree_id": "wt_a"}),
        json!({"type": "worktree_removed", "workspace_id": "wsp_a", "worktree_id": "wt_a"}),
        json!({"type": "agent_created", "workspace_id": "wsp_a", "worktree_id": "wt_a", "agent_id": "agt_a"}),
        json!({"type": "agent_status_changed", "agent_id": "agt_a", "from": "ready", "to": "working"}),
        json!({"type": "agent_deleted", "agent_id": "agt_a"}),
        json!({"type": "service_access_granted", "grant": {
            "services": ["example"], "authorized_by": "owner", "authorized_at": at,
            "credential_generation_floor": 7,
        }}),
        json!({"type": "service_access_revised", "scope": {
            "revision": 7, "services": ["example"], "authorized_by": "owner", "authorized_at": at,
            "credential_generation_floor": 7, "runtime_services": ["example"],
            "runtime": {"runtime_id": "run_a", "runtime_version": "1", "bound_at": at},
        }}),
        json!({"type": "runtime_recovery_admitted", "previous_status": "failed",
        "target_runtime_version": "1", "proof": {
            "sandbox_id": "sbx_example", "runtime_id": "run_a", "runtime_generation": 7,
            "home_identity": "home", "boot_id": null, "runtime_process_absent": true,
            "requires_native_quiescence": false, "provider_plan": {},
            "provider_plan_sha256": "00", "conversations": [],
        }}),
        json!({"type": "runtime_recovery_quiesced", "receipt": {
            "operation_id": "op_a", "runtime_id": "run_a", "runtime_generation": 7,
            "home_identity": "home", "boot_id": null, "provider_plan_sha256": "00",
            "runtime_process_absent": true, "conversations": [], "completed_at": at,
        }}),
        json!({"type": "pause_cancellation_requested", "op_id": "op_a", "op_fence": 7}),
        json!({"type": "recovery_pause_cancelled", "op_id": "op_a", "op_fence": 7}),
        json!({"type": "revived"}),
        json!({"type": "home_restored", "restore_id": "res_a", "backup_id": "bak_a", "restored_to": "home"}),
        json!({"type": "rotated", "runtime_version": "1"}),
        json!({"type": "failed", "failure": failure}),
    ];
    let mut names = std::collections::BTreeSet::new();
    for value in other {
        let kind: SandboxEventKind = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(value["type"], event_name(&kind));
        assert_eq!(credential_event(&kind), CredentialEvent::Other, "{value}");
        names.insert(event_name(&kind));
    }
    let historical = SandboxEventKind::Historical(json!({
        "type": "credential_changed", "key_generation": 7,
    }));
    assert_eq!(credential_event(&historical), CredentialEvent::Other);
    names.insert(event_name(&historical));
    let changed = SandboxEventKind::CredentialChanged { key_generation: 7 };
    assert_eq!(credential_event(&changed), CredentialEvent::Changed(7));
    names.insert(event_name(&changed));
    let renewal = SandboxEventKind::CredentialRenewalApprovalRequired { key_generation: 8 };
    assert_eq!(
        credential_event(&renewal),
        CredentialEvent::RenewalApprovalRequired(8),
    );
    names.insert(event_name(&renewal));
    assert_eq!(names.len(), 24);
}

#[test]
fn every_stored_renewal_marker_keeps_its_own_name() {
    assert_eq!(renewal_marker(&Document::new()), RenewalMarker::Missing);
    let mut set = 0;
    for (name, value) in super::bson_values::every_value() {
        let marker = renewal_marker(&doc! {"credential_renewal_requires_approval": value});
        if name == "true" {
            set += 1;
            assert_eq!(marker, RenewalMarker::Set);
        } else {
            assert_eq!(marker, RenewalMarker::Invalid, "{name}");
        }
    }
    assert_eq!(set, 1);
}

#[test]
fn sandbox_retry_cursor_uses_latest_progress_or_zero() {
    assert_eq!(sandbox_retry_cursor(None), 0);
    assert_eq!(sandbox_retry_cursor(Some(4)), 4);
    assert_eq!(sandbox_retry_cursor(Some(u64::MAX)), u64::MAX);
}

#[test]
fn snapshot_confirmation_distinguishes_missing_and_conflicting_events() {
    use cma_core_store::sandbox_storage::event_rules::{
        confirm_snapshot_event, SnapshotEventConflict,
    };

    assert_eq!(
        confirm_snapshot_event(Some((1, "created")), &(1, "created"), PartialEq::eq),
        Ok(Some((1, "created")))
    );
    assert_eq!(
        confirm_snapshot_event(Some((1, "changed")), &(1, "created"), PartialEq::eq),
        Err(SnapshotEventConflict)
    );
    assert_eq!(
        confirm_snapshot_event(None, &(1, "created"), |_, _| panic!("no event to compare")),
        Ok(None)
    );
}

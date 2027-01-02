//! Codec shapes only. Some historical fields cannot coexist in an admitted operation.
use super::sandbox_tests::{lease, lease_fixture};
use super::*;
use layer2_core::ids::{SandboxId, SandboxProfileId, SubjectId};
use layer2_core::sandbox::{lifecycle::MajorOpKind, retirement_archive::*, store::*, *};
use layer3_adapter::{
    HomeVolumeAttachment, HomeVolumePolicy, HomeVolumeReceipt, HomeVolumeRequest,
    RuntimeStartupPolicyObservation, RuntimeStatus,
};

fn runtime() -> RuntimeBinding {
    RuntimeBinding {
        boot_id: None,
        runtime_id: "runtime".into(),
        runtime_version: "v1".into(),
        provision_generation: None,
        bound_at: NOW.into(),
    }
}

fn runtime_doc() -> Document {
    doc! {"runtime_id":"runtime","runtime_version":"v1","bound_at":NOW}
}

fn attachment() -> HomeVolumeAttachment {
    HomeVolumeAttachment {
        request: HomeVolumeRequest {
            volume_id: "volume".into(),
            sandbox_id: "sandbox".into(),
            scope: None,
            policy: HomeVolumePolicy {
                mode: Default::default(),
                storage_class: "sample".into(),
                capacity_gib: 2,
                template_name: String::new(),
                template_generation: String::new(),
            },
        },
        receipt: HomeVolumeReceipt {
            native_authority: None,
            volume_id: "volume".into(),
            request_sha256: "request".into(),
            storage_reference: "reference".into(),
            storage_generation: "generation".into(),
        },
    }
}

fn attachment_doc() -> Document {
    doc! {"request":{"volume_id":"volume","sandbox_id":"sandbox",
    "policy":{"storage_class":"sample","capacity_gib":2_i64}},
    "receipt":{"volume_id":"volume","request_sha256":"request",
        "storage_reference":"reference","storage_generation":"generation"}}
}

fn migration() -> RuntimeMigrationAdmissionBasis {
    RuntimeMigrationAdmissionBasis {
        authority_id: "authority".into(),
        policy_id: "policy".into(),
        request_key: "request".into(),
        identity: RuntimeMigrationIdentity {
            sandbox_id: SandboxId("sandbox".into()),
            owner: SubjectId("owner".into()),
            revision: 2,
            profile_id: SandboxProfileId("profile".into()),
            profile_revision: 1,
            profile_digest: "digest".into(),
            home: attachment(),
            runtime: None,
            effective_image: "v1".into(),
        },
        authority_issued_at_ms: 10,
        authority_expires_at_ms: 20,
        approved_target: "v2".into(),
        source_runtime: None,
        clearance: RuntimeMigrationClearance::Paused,
        admitted_at: NOW.into(),
        previous_request_keys: vec![],
        earlier_admissions: vec![],
    }
}

fn migration_doc() -> Document {
    doc! {"authority_id":"authority","policy_id":"policy","request_key":"request",
    "identity":{"sandbox_id":"sandbox","owner":"owner","revision":2_i64,
        "profile_id":"profile","profile_revision":1_i64,"profile_digest":"digest",
        "home":attachment_doc(),"runtime":null,"effective_image":"v1"},
    "authority_issued_at_ms":10_i64,"authority_expires_at_ms":20_i64,
    "approved_target":"v2","source_runtime":null,"clearance":{"kind":"paused"},
    "admitted_at":NOW,"previous_request_keys":[]}
}

fn recovery() -> SandboxUnpublishedRecoveryState {
    SandboxUnpublishedRecoveryState {
        operation_id: "operation".into(),
        admitted_at: NOW.into(),
        identity: SandboxRotationIdentity {
            sandbox_id: SandboxId("sandbox".into()),
            owner: SubjectId("owner".into()),
            profile_id: SandboxProfileId("profile".into()),
            profile_revision: 1,
            profile_digest: "digest".into(),
            agents: vec![],
        },
        reserved_predecessor: Some(lease(MajorOpKind::ReviveSandbox)),
        proof: Box::new(SandboxUnpublishedRecoveryProof {
            sandbox_id: SandboxId("sandbox".into()),
            runtime_id: "runtime".into(),
            runtime_generation: 3,
            reserved_provision: Some(reservation()),
            observed_provision_generation: Some(4),
            home_identity: "home".into(),
            boot_id: Some("boot".into()),
            runtime_process_absent: true,
            requires_native_quiescence: true,
            provider_plan: serde_json::json!({}),
            provider_plan_sha256: "plan".into(),
            conversations: vec![],
        }),
        quiescence: Some(SandboxUnpublishedRecoveryQuiescence {
            operation_id: "operation".into(),
            runtime_id: "runtime".into(),
            runtime_generation: 3,
            home_identity: "home".into(),
            boot_id: None,
            provider_plan_sha256: "plan".into(),
            runtime_process_absent: true,
            conversations: vec![],
            completed_at: NOW.into(),
        }),
    }
}

fn recovery_doc() -> Document {
    doc! {"operation_id":"operation","admitted_at":NOW,
    "identity":{"sandbox_id":"sandbox","owner":"owner","profile_id":"profile",
        "profile_revision":1_i64,"profile_digest":"digest","agents":[]},
    "reserved_predecessor":lease_fixture("revive_sandbox"),
    "proof":{"sandbox_id":"sandbox","runtime_id":"runtime","runtime_generation":3_i64,
        "reserved_provision":reservation_doc(),"observed_provision_generation":4_i64,
        "home_identity":"home","boot_id":"boot","runtime_process_absent":true,
        "requires_native_quiescence":true,"provider_plan":{},"provider_plan_sha256":"plan","conversations":[]},
    "quiescence":{"operation_id":"operation","runtime_id":"runtime","runtime_generation":3_i64,
        "home_identity":"home","boot_id":null,"provider_plan_sha256":"plan","runtime_process_absent":true,"conversations":[],"completed_at":NOW}}
}

fn reservation() -> SandboxRuntimeProvisionReservation {
    SandboxRuntimeProvisionReservation {
        operation_id: "operation".into(),
        generation: 4,
    }
}

fn reservation_doc() -> Document {
    doc! {"operation_id":"operation","generation":4_i64}
}

fn checkpoint(epoch: u64) -> SandboxCheckpointRef {
    SandboxCheckpointRef {
        epoch,
        object_reference: "object".into(),
        sha256: "digest".into(),
        conversations: vec![],
        sealed_at: NOW.into(),
        manifest_sha256: "manifest".into(),
    }
}

fn checkpoint_doc(epoch: i64) -> Document {
    doc! {"epoch":epoch,"object_reference":"object","sha256":"digest","conversations":[],
    "sealed_at":NOW,"manifest_sha256":"manifest"}
}

fn startup() -> RetainedRuntimePolicyBinding {
    RetainedRuntimePolicyBinding {
        observation: RuntimeStartupPolicyObservation {
            runtime: RuntimeStatus {
                agent_browser: false,
                agent_filesystem: false,
                agent_attachment_upload: false,
                agent_skill_install: false,
                agent_skill_upgrade: false,
                agent_model_catalog: false,
                exact_github_credential_route: false,
                github_repository_scope: false,
                sandbox_id: "sandbox".into(),
                generation: 3,
                home_identity: "home".into(),
                boot_id: "boot".into(),
                installation_ready: true,
                credential_ready: false,
                restore_pending: false,
                agent_processes: 1,
                owner_watermark: None,
            },
            legacy_journal_recovery_enabled: true,
        },
    }
}

fn startup_doc() -> Document {
    doc! {"observation":{"runtime":{"sandbox_id":"sandbox","generation":3_i64,
    "home_identity":"home","boot_id":"boot","installation_ready":true,"credential_ready":false,
    "restore_pending":false,"agent_processes":1_i32},"legacy_journal_recovery_enabled":true}}
}

fn capture_doc() -> Document {
    doc! {"capture_id":"capture","started_at":NOW,"runtime":runtime_doc(),"checkpoint_epoch":5_i64,
    "phase":"capture","work":{"ready_at":NOW,"next_fence":1_i64,"attempts":0_i64}}
}

fn background_doc() -> Document {
    doc! {"plan":{"snapshot":{"capture_id":"capture","epoch":5_i64,"home":attachment_doc(),"snapshot_class":"test"},
    "runtime":runtime_doc(),"conversations":[],"image":"v1"},
    "progress":{"snapshot":null,"view":null,"job":null,"uploaded":null,"published":false,"cancelled":false},
    "started_at":NOW,"work":{"ready_at":NOW,"next_fence":1_i64,"attempts":0_i64}}
}

#[test]
fn lifecycle_fields_have_both_sparse_and_populated_byte_cases() {
    let home = SandboxHome {
        request: attachment().request,
        receipt: Some(attachment().receipt),
        released: false,
        native_pool: None,
    };
    let mut home_doc = attachment_doc();
    home_doc.insert("released", false);
    let recovery_home = SandboxHomeRecovery {
        home_identity: "home".into(),
        source_generation: 3,
        resume_pause: None,
    };
    let custom = SandboxCustomRuntimeState {
        effective_image: "v2".into(),
        migration: SandboxCustomRuntimeMigration {
            request_key: "request".into(),
            expected_revision: 2,
            expected_image: "v1".into(),
            target_image: "v2".into(),
            origin: SandboxCustomRuntimeOrigin {
                sandbox_id: SandboxId("sandbox".into()),
                owner: SubjectId("owner".into()),
                profile_id: SandboxProfileId("profile".into()),
                profile_revision: 1,
                profile_digest: "digest".into(),
                profile_image: "v1".into(),
                home: attachment(),
            },
        },
        source_generation: 3,
        completed_at: Some(NOW.into()),
        admission_basis: Some(Box::new(migration())),
    };
    // The two work types are private to Layer 2. Seed just those fields
    // through the public decoder, independently of the containing serializers.
    let capture = capture_fixture();
    let background = SandboxBackgroundCheckpoint {
        plan: SandboxBackgroundCheckpointPlan {
            snapshot: layer3_adapter::HomeSnapshotRequest {
                capture_id: "capture".into(),
                epoch: 5,
                home: attachment(),
                snapshot_class: "test".into(),
            },
            runtime: runtime(),
            conversations: vec![],
            image: "v1".into(),
        },
        progress: SandboxBackgroundCheckpointProgress {
            snapshot: None,
            view: None,
            job: None,
            uploaded: None,
            published: false,
            cancelled: false,
        },
        started_at: NOW.into(),
        work: serde_json::from_value(
            serde_json::json!({"ready_at":NOW,"next_fence":1,"attempts":0}),
        )
        .unwrap(),
    };
    let mut value = SandboxLifecycleMetadata {
        next_authority: 8,
        retirement_archive: Some(RetirementArchiveRequirement {
            format: 1,
            operation_id: "archive".into(),
            plan_sha256: "plan".into(),
            source_sha256: "source".into(),
            exclusion_sha256: "exclusion".into(),
            verified: None,
        }),
        interruption: Some(SandboxInterruption {
            cause: SandboxInterruptionCause::OutOfMemory,
            detected_at: NOW.into(),
            memory_limit_mib: 2048,
        }),
        home: Some(Box::new(home.clone())),
        home_recovery: Some(Box::new(SandboxHomeRecovery {
            home_identity: "home".into(),
            source_generation: 3,
            resume_pause: Some(SandboxRecoveryPause {
                notice: Some("pause".into()),
            }),
        })),
        home_restore: Some(Box::new(SandboxHomeRestore {
            restore_id: "restore".into(),
            backup_id: "backup".into(),
            operation_id: "operation".into(),
            requested_at: NOW.into(),
            requested_by: SubjectId("owner".into()),
            key_sha256: "sample".into(),
            evidence: SandboxHomeRestoreEvidence {
                kind: SandboxHomeRestoreEvidenceKind::Gone,
                observed_at: NOW.into(),
                observed_storage_generation: None,
            },
            replace_existing_home: None,
            receipt: None,
        })),
        superseded_homes: vec![SandboxSupersededHome {
            restore_id: "restore".into(),
            home: Box::new(home),
            home_identity: "home".into(),
            source_generation: 3,
            superseded_at: NOW.into(),
        }],
        runtime_generation_high_water: 4,
        runtime_provision: Some(reservation()),
        failed_provision: Some(Box::new(SandboxFailedRuntimeProvision {
            owner: SubjectId("owner".into()),
            reservation: reservation(),
            operation: lease(MajorOpKind::ReviveSandbox),
            source: runtime(),
            home: recovery_home,
        })),
        suspended_runtime: Some(Box::new(runtime())),
        checkpoint_capture: Some(capture),
        background_checkpoint: Some(Box::new(background)),
        checkpoint_epoch_high_water: 5,
        checkpoint_capture_completed_at: Some(NOW.into()),
        checkpoints: SandboxCheckpointHistory {
            latest: Some(checkpoint(4)),
            previous: Some(checkpoint(3)),
        },
        paused_notice: Some("notice".into()),
        rotation: SandboxRotationAccounting {
            rotations: 1,
            rotated_at: Some(NOW.into()),
        },
        runtime_update: Some(SandboxRuntimeUpdateState {
            checked_at: NOW.into(),
            observed_version: "v1".into(),
            request: Some(SandboxRuntimeUpdateRequest {
                target_version: "v2".into(),
                requested_at: NOW.into(),
                automatic: false,
                started_at: Some(NOW.into()),
                completed_at: None,
                failed_at: Some(NOW.into()),
                failure: Some(failure()),
                retained_transition: None,
            }),
        }),
        pending_followup_update: None,
        op_lease: None,
        committed_revive_failure: None,
            revive_consent: None,
        owner_slot_released: false,
        rollback_image: None,
        settled_rollback_update: false,
        runtime_image_origin: Some(SandboxRuntimeImageOrigin::ManagedMachine),
        trigger_machine_image: Some("image".into()),
        retained_startup_policy: Some(Box::new(startup())),
        custom_runtime: Some(Box::new(custom)),
        runtime_migration_admission: Some(Box::new(migration())),
        unpublished_recovery: Some(Box::new(recovery())),
        unpublished_recovery_attempted: true,
    };
    let mut expected = doc! {
        "next_authority":8_i64,
        "retirement_archive":{"format":1_i64,"operation_id":"archive","plan_sha256":"plan","source_sha256":"source",
            "exclusion_sha256":"exclusion","verified":null},
        "interruption":{"cause":"out_of_memory","detected_at":NOW,"memory_limit_mib":2048_i64},
        "home":home_doc.clone(),
        "home_recovery":{"home_identity":"home","source_generation":3_i64,"resume_pause":{"notice":"pause"}},
        "home_restore":{"restore_id":"restore","backup_id":"backup","operation_id":"operation","requested_at":NOW,
            "requested_by":"owner","key_sha256":"sample","evidence":{"kind":"gone","observed_at":NOW}},
        "superseded_homes":[{"restore_id":"restore","home":home_doc,"home_identity":"home","source_generation":3_i64,"superseded_at":NOW}],
        "runtime_generation_high_water":4_i64,"runtime_provision":reservation_doc(),
        "failed_provision":{"owner":"owner","reservation":reservation_doc(),"operation":lease_fixture("revive_sandbox"),
            "source":runtime_doc(),"home":{"home_identity":"home","source_generation":3_i64}},
        "suspended_runtime":runtime_doc(),"checkpoint_capture":capture_doc(),"background_checkpoint":background_doc(),
        "checkpoint_epoch_high_water":5_i64,"checkpoint_capture_completed_at":NOW,
        "checkpoints":{"latest":checkpoint_doc(4),"previous":checkpoint_doc(3)},
        "paused_notice":"notice","rotation":{"rotations":1_i64,"rotated_at":NOW},
        "runtime_update":{"checked_at":NOW,"observed_version":"v1","request":{"target_version":"v2","requested_at":NOW,
            "automatic":false,"started_at":NOW,"failed_at":NOW,"failure":{"class":"fixture_failure","detail":"synthetic detail"}}},
        "runtime_image_origin":"managed_machine","trigger_machine_image":"image",
        "retained_startup_policy":startup_doc(),
        "custom_runtime":{"effective_image":"v2","migration":{"request_key":"request","expected_revision":2_i64,
            "expected_image":"v1","target_image":"v2","origin":{"sandbox_id":"sandbox","owner":"owner","profile_id":"profile",
                "profile_revision":1_i64,"profile_digest":"digest","profile_image":"v1","home":attachment_doc()}},
            "source_generation":3_i64,"completed_at":NOW,"admission_basis":migration_doc()},
        "runtime_migration_admission":migration_doc(),"unpublished_recovery":recovery_doc(),
        "unpublished_recovery_attempted":true,
    };
    check_fragment("lifecycle", &value, &expected);
    let mut pending = value.custom_runtime.as_deref().unwrap().clone();
    pending.completed_at = None;
    pending.admission_basis = None;
    let mut pending_doc = expected.get_document("custom_runtime").unwrap().clone();
    pending_doc.remove("completed_at");
    pending_doc.remove("admission_basis");
    check_fragment("pending migration", &pending, &pending_doc);
    check_fragment(
        "no recovery notice",
        &SandboxRecoveryPause { notice: None },
        &doc! {"notice":null},
    );
    let mut sparse = super::sandbox_tests::minimal_row();
    let empty = sparse
        .get_document_mut("record")
        .unwrap()
        .get_document("lifecycle")
        .unwrap();
    check_fragment(
        "empty lifecycle",
        &SandboxLifecycleMetadata::default(),
        empty,
    );
    // This receipt and flag are derived on reads and never serialized.
    value.committed_revive_failure = Some((2, "runtime_unavailable"));
    value.revive_consent = Some((vec!["model".into()],None));
    value.settled_rollback_update = true;
    assert_bytes(
        "derived metadata",
        mongodb::bson::serialize_to_document(&value).unwrap(),
        &expected,
    );
    // A legacy export marker is consumed but never written back.
    expected
        .get_document_mut("background_checkpoint")
        .unwrap()
        .get_document_mut("work")
        .unwrap()
        .insert("step", doc! {"kind":"run_lifecycle_operation"});
    value.committed_revive_failure = None;
    value.revive_consent = None;
    value.settled_rollback_update = false;
    assert_eq!(
        mongodb::bson::deserialize_from_document::<SandboxLifecycleMetadata>(from_bytes(&expected))
            .unwrap(),
        value
    );
}

#[test]
fn migration_requires_the_version_five_work_envelope() {
    use crate::store::work_schema;
    let mut value = super::sandbox_tests::sandbox_fixture();
    value.lifecycle.runtime_migration_admission = Some(Box::new(migration()));
    let mut row = super::sandbox_tests::minimal_row();
    let body = row.get_document_mut("record").unwrap();
    body.get_document_mut("lifecycle")
        .unwrap()
        .insert("runtime_migration_admission", migration_doc());
    check_fragment("migration", &value, body);
    assert_eq!(work_schema::sandbox_version(&value), 5);
    let mut written = row.clone();
    written.insert("document_schema_version", 5_i64);
    assert_bytes(
        "version five",
        crate::store::sandboxes::sandbox_document(&value, 9).unwrap(),
        &written,
    );
    assert_eq!(
        crate::store::sandboxes::read_sandbox(&from_bytes(&written)).unwrap(),
        value
    );
    assert!(work_schema::read::<Sandbox>(&from_bytes(&row)).is_err());
    for version in [Bson::Int32(5), Bson::Int64(5)] {
        row.insert("document_schema_version", version);
        assert_eq!(
            work_schema::read::<Sandbox>(&from_bytes(&row)).unwrap(),
            value
        );
    }
}

#[test]
fn lifecycle_projection_preserves_the_settled_fence_and_defaults() {
    use layer2_core::sandbox::lifecycle::{PendingFollowupUpdate, SandboxLifecycle};
    let mut state = SandboxLifecycle {
        status: SandboxStatus::Paused,
        op_lease: None,
        rollback_image: None,
        pending_dir_tombstones: vec![],
        pending_followup_update: None,
        owner_slot_released: false,
    };
    let old = doc! {"status":"paused"};
    assert_eq!(
        mongodb::bson::deserialize_from_document::<SandboxLifecycle>(from_bytes(&old)).unwrap(),
        state
    );
    check_fragment(
        "settled lifecycle",
        &state,
        &doc! {"status":"paused","owner_slot_released":false},
    );
    let pin = format!("fixture@sha256:{}", "a".repeat(64));
    state.op_lease = Some(lease(MajorOpKind::ReviveSandbox));
    state.rollback_image = Some("original".into());
    state.pending_dir_tombstones.push("previous".into());
    state.pending_followup_update = Some(PendingFollowupUpdate::try_from(pin.clone()).unwrap());
    state.owner_slot_released = true;
    check_fragment(
        "lifecycle projection",
        &state,
        &doc! {
            "status":"paused","op_lease":lease_fixture("revive_sandbox"),"rollback_image":"original",
            "pending_dir_tombstones":["previous"],"pending_followup_update":pin,"owner_slot_released":true
        },
    );
}

#[test]
fn completed_restore_and_archive_receipts_are_not_omitted() {
    let restore = SandboxHomeRestore {
        restore_id: "restore".into(),
        backup_id: "backup".into(),
        operation_id: "operation".into(),
        requested_at: NOW.into(),
        requested_by: SubjectId("owner".into()),
        key_sha256: "sample".into(),
        evidence: SandboxHomeRestoreEvidence {
            kind: SandboxHomeRestoreEvidenceKind::Present,
            observed_at: NOW.into(),
            observed_storage_generation: Some("generation".into()),
        },
        replace_existing_home: Some(SandboxHomeRestoreAttestation {
            storage_generation: "generation".into(),
        }),
        receipt: Some(SandboxHomeRestoreReceipt {
            inventory_sha256: "inventory".into(),
            restored_to: "target".into(),
            completed_at: NOW.into(),
            home_identity: "home".into(),
            source_generation: 3,
            covered_agents: vec![],
            uncovered_agents: vec![],
            missing_workspaces: vec![],
            missing_worktrees: vec![],
            removed_agent_homes: vec![],
            removed_worktrees: vec![],
        }),
    };
    check_fragment(
        "restored home",
        &restore,
        &doc! {
            "restore_id":"restore","backup_id":"backup","operation_id":"operation","requested_at":NOW,
            "requested_by":"owner","key_sha256":"sample","evidence":{"kind":"present","observed_at":NOW,
                "observed_storage_generation":"generation"},"replace_existing_home":{"storage_generation":"generation"},
            "receipt":{"inventory_sha256":"inventory","restored_to":"target","completed_at":NOW,"home_identity":"home",
                "source_generation":3_i64,"covered_agents":[],"uncovered_agents":[],"missing_workspaces":[],
                "missing_worktrees":[],"removed_agent_homes":[],"removed_worktrees":[]}
        },
    );
    let archive = RetirementArchiveRequirement {
        format: 1,
        operation_id: "archive".into(),
        plan_sha256: "plan".into(),
        source_sha256: "source".into(),
        exclusion_sha256: "exclusion".into(),
        verified: Some(RetirementArchiveReceipt {
            manifest_sha256: "manifest".into(),
            custody_sha256: "custody".into(),
            verification_sha256: "verification".into(),
        }),
    };
    check_fragment(
        "archive verified",
        &archive,
        &doc! {
            "format":1_i64,"operation_id":"archive","plan_sha256":"plan","source_sha256":"source",
            "exclusion_sha256":"exclusion","verified":{"manifest_sha256":"manifest",
                "custody_sha256":"custody","verification_sha256":"verification"}
        },
    );
}

#[test]
fn runtime_update_pins_missing_request_and_successful_retained_transition() {
    use layer3_adapter::RetainedStartupPolicyPredecessor;
    let mut update = SandboxRuntimeUpdateState {
        checked_at: NOW.into(),
        observed_version: "v1".into(),
        request: None,
    };
    let mut expected = doc! {"checked_at":NOW,"observed_version":"v1"};
    check_fragment("no request", &update, &expected);
    let mut request = SandboxRuntimeUpdateRequest {
        target_version: "v2".into(),
        requested_at: NOW.into(),
        automatic: false,
        started_at: None,
        completed_at: None,
        failed_at: None,
        failure: None,
        retained_transition: None,
    };
    check_fragment(
        "pending request",
        &request,
        &doc! {"target_version":"v2","requested_at":NOW,"automatic":false},
    );
    request.started_at = Some(NOW.into());
    request.completed_at = Some(NOW.into());
    request.retained_transition = Some(Box::new(RetainedRuntimeTransition {
        request: RetainedRuntimeTransitionRequest {
            sandbox_id: SandboxId("sandbox".into()),
            owner: SubjectId("owner".into()),
            expected_revision: 2,
            grant_id: "grant".into(),
            policy_revision: 1,
            predecessor: RetainedStartupPolicyPredecessor {
                uid: "uid".into(),
                resource_version: "revision".into(),
                request_sha256: "request".into(),
                home_identity: "home".into(),
                image: "v1".into(),
                generation: 3,
                journal_recovery: false,
            },
            target_image: "v2".into(),
            target_config_digest: "digest".into(),
            journal_recovery: true,
        },
        successor_generation: 4,
        operation_id: "operation".into(),
    }));
    update.request = Some(request);
    expected.insert("request",doc! {
        "target_version":"v2","requested_at":NOW,"automatic":false,"started_at":NOW,"completed_at":NOW,
        "retained_transition":{"request":{"sandbox_id":"sandbox","owner":"owner","expected_revision":2_i64,
            "grant_id":"grant","policy_revision":1_i64,"predecessor":{"uid":"uid","resource_version":"revision",
            "request_sha256":"request","home_identity":"home","image":"v1","generation":3_i64,"journal_recovery":false},
            "target_image":"v2","target_config_digest":"digest","journal_recovery":true},
            "successor_generation":4_i64,"operation_id":"operation"}
    });
    check_fragment("retained transition", &update, &expected);
}

fn capture_fixture() -> SandboxCheckpointCapture {
    SandboxCheckpointCapture {
        capture_id: "capture".into(),
        started_at: NOW.into(),
        runtime: runtime(),
        checkpoint_epoch: 5,
        phase: SandboxCheckpointCapturePhase::Capture,
        work: serde_json::from_value(
            serde_json::json!({"ready_at":NOW,"next_fence":1,"attempts":0}),
        )
        .unwrap(),
    }
}

#[test]
fn historical_checkpoint_authority_is_normalized_before_decoding() {
    // Retained captures used an authority object instead of capture_id and
    // started_at. Freeze the synthetic writer-resume identity independently.
    let mut old = super::sandbox_tests::minimal_row();
    let lifecycle = old
        .get_document_mut("record")
        .unwrap()
        .get_document_mut("lifecycle")
        .unwrap();
    lifecycle.insert("next_authority", 2_i64);
    let mut old_capture = capture_doc();
    old_capture.remove("capture_id");
    old_capture.remove("started_at");
    let identity = "ce1c5b8e25c7c9984d7d6384c69e6ad446f592c5b0b84b8c6df4972035d29c2d";
    old_capture.insert(
        "authority",
        doc! {
            "operation_id":"sandbox-lifecycle-v1:sbx_format_pin:1","generation":1_i32,
            "requested_at":NOW,"writer_resume_token":identity
        },
    );
    lifecycle.insert("checkpoint_capture", old_capture);
    let mut restored = super::sandbox_tests::sandbox_fixture();
    restored.lifecycle.next_authority = 2;
    let mut capture = capture_fixture();
    capture.capture_id = identity.into();
    restored.lifecycle.checkpoint_capture = Some(capture);
    let actual = crate::store::work_schema::read::<Sandbox>(&from_bytes(&old)).unwrap();
    assert_eq!(actual, restored);
}

#[test]
fn recovery_before_quiescence_and_without_reservations() {
    let mut value = recovery();
    let mut row = recovery_doc();
    value.quiescence.as_mut().unwrap().boot_id = Some("boot".into());
    row.get_document_mut("quiescence")
        .unwrap()
        .insert("boot_id", "boot");
    check_fragment("completed recovery", &value, &row);
    value.reserved_predecessor = None;
    value.quiescence = None;
    value.proof.reserved_provision = None;
    value.proof.observed_provision_generation = None;
    value.proof.boot_id = None;
    row.remove("reserved_predecessor");
    row.remove("quiescence");
    let proof = row.get_document_mut("proof").unwrap();
    proof.remove("reserved_provision");
    proof.remove("observed_provision_generation");
    proof.insert("boot_id", Bson::Null);
    check_fragment("unreserved recovery", &value, &row);
}

#[test]
fn checkpoint_leases_and_export_progress_preserve_nulls_and_receipts() {
    use layer3_adapter::{
        CheckpointReceipt, HomeSnapshotExportJobObservation, HomeSnapshotExportJobPhase,
        HomeSnapshotExportJobReceipt, HomeSnapshotExportReceipt, HomeSnapshotObservation,
        HomeSnapshotReceipt, HomeSnapshotViewObservation, HomeSnapshotViewReceipt, WriterState,
    };
    verify_tags! {
        HomeSnapshotExportJobPhase { Pending=>"pending", Exporting=>"exporting", Ready=>"ready", Failed=>"failed" },
        WriterState { Resumed=>"resumed", Held=>"held" },
    }
    let mut capture = capture_fixture();
    capture.work.next_fence = 2;
    capture.work.lease = Some(SandboxWorkLease {
        holder: "worker".into(),
        fence: 1,
        expires_at: "later".into(),
    });
    let work = doc! {"ready_at":NOW,"next_fence":2_i64,"attempts":0_i64,
    "lease":{"holder":"worker","fence":1_i64,"expires_at":"later"}};
    check_fragment("capture lease", &capture.work, &work);
    let mut export: SandboxBackgroundCheckpoint =
        mongodb::bson::deserialize_from_document(from_bytes(&background_doc())).unwrap();
    export.work.next_fence = 2;
    export.work.lease = Some(
        serde_json::from_value(serde_json::json!(
            {"holder":"worker","fence":1,"expires_at":"later"}
        ))
        .unwrap(),
    );
    check_fragment("background lease", &export.work, &work);
    let mut view = HomeSnapshotViewObservation {
        receipt: HomeSnapshotViewReceipt {
            request_sha256: "view".into(),
            volume_reference: "volume".into(),
            volume_generation: "generation".into(),
        },
        bound_volume: None,
    };
    let mut view_doc = doc! {"receipt":{"request_sha256":"view","volume_reference":"volume","volume_generation":"generation"},"bound_volume":null};
    check_fragment("unbound", &view, &view_doc);
    view.bound_volume = Some("volume".into());
    view_doc.insert("bound_volume", "volume");
    let mut snapshot = HomeSnapshotObservation {
        receipt: HomeSnapshotReceipt {
            capture_id: "capture".into(),
            request_sha256: "request".into(),
            snapshot_reference: "snapshot".into(),
            snapshot_generation: "generation".into(),
        },
        captured_at: None,
        ready: false,
    };
    let mut snapshot_doc = doc! {"receipt":{"capture_id":"capture","request_sha256":"request","snapshot_reference":"snapshot",
    "snapshot_generation":"generation"},"captured_at":null,"ready":false};
    check_fragment("pending snapshot", &snapshot, &snapshot_doc);
    snapshot.captured_at = Some(NOW.into());
    snapshot.ready = true;
    snapshot_doc.insert("captured_at", NOW);
    snapshot_doc.insert("ready", true);
    let progress = SandboxBackgroundCheckpointProgress {
        snapshot: Some(snapshot),
        view: Some(view.clone()),
        job: Some(HomeSnapshotExportJobObservation {
            receipt: HomeSnapshotExportJobReceipt {
                request_sha256: "job".into(),
                pod_reference: "export".into(),
                pod_generation: "generation".into(),
            },
            view,
            phase: HomeSnapshotExportJobPhase::Ready,
        }),
        uploaded: Some(HomeSnapshotExportReceipt {
            request_sha256: "upload".into(),
            checkpoint: CheckpointReceipt {
                epoch: 5,
                object_reference: "object".into(),
                sha256: "digest".into(),
                writers: WriterState::Resumed,
            },
            archive_bytes: 42,
            conversations: vec![],
        }),
        published: true,
        cancelled: false,
    };
    check_fragment(
        "exported snapshot",
        &progress,
        &doc! {
            "snapshot":snapshot_doc,"view":view_doc.clone(),
            "job":{"receipt":{"request_sha256":"job","pod_reference":"export","pod_generation":"generation"},"view":view_doc,"phase":"ready"},
            "uploaded":{"request_sha256":"upload","checkpoint":{"epoch":5_i64,"object_reference":"object","sha256":"digest","writers":"resumed"},
                "archive_bytes":42_i64,"conversations":[]},
            "published":true,"cancelled":false
        },
    );
}

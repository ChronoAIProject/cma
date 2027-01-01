use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};
use cma_sandbox_domain::lifecycle_metadata::rules::{
    check_numbered_lifecycle, clear_cancelled_operation, failed_update_is_invalid,
    home_recovery_context_is_invalid, lifecycle_authority_is_invalid, lifecycle_numbered_lease,
    lifecycle_requires_numbered_lease, lifecycle_text_has_control, paused_evidence_is_missing,
    paused_notice_is_invalid, paused_notice_status_is_invalid, recovery_attempt_is_unowned,
    released_home_is_allowed, retained_home_custody_is_invalid, select_home_recovery_source,
    validate_lifecycle_sources, NumberedLifecycleHome,
};
use cma_sandbox_domain::status::SandboxStatus;
use cma_sandbox_domain::SandboxModelError;

#[test]
fn paused_notice_counts_utf8_bytes_and_refuses_controls() {
    assert!(!paused_notice_is_invalid(None));
    for text in ["", " \u{2003}", "good\n", "good\u{9f}"] {
        assert!(paused_notice_is_invalid(Some(text)));
    }
    assert!(!paused_notice_is_invalid(Some(&"é".repeat(256))));
    assert!(paused_notice_is_invalid(Some(&"é".repeat(257))));
    for scalar in ['\0', '\u{1f}', ' ', '\u{7e}', '\u{7f}', '\u{9f}', '\u{a0}'] {
        assert_eq!(
            lifecycle_text_has_control(&scalar.to_string()),
            scalar.is_control()
        );
    }
}

#[test]
fn numbered_lifecycle_keeps_lease_home_and_status_order() {
    let lease = ActiveOpLease::successor(
        None,
        "é".repeat(128),
        MajorOpKind::PauseSandbox,
        " worker ".into(),
        1,
    )
    .unwrap();
    let home = Some(NumberedLifecycleHome {
        released: false,
        has_receipt: true,
    });
    let invalid = Err(SandboxModelError::InvalidValue {
        field: "sandbox.lifecycle",
    });
    for status in [SandboxStatus::Pausing, SandboxStatus::Reviving] {
        assert_eq!(
            check_numbered_lifecycle(lease.observe(), home, false, || status),
            invalid
        );
        assert_eq!(
            check_numbered_lifecycle(lease.observe(), home, true, || status),
            Ok(())
        );
    }
    assert_eq!(
        check_numbered_lifecycle(lease.observe(), home, false, || SandboxStatus::Rotating),
        Ok(())
    );
    for unavailable in [
        None,
        Some(NumberedLifecycleHome {
            released: true,
            has_receipt: true,
        }),
        Some(NumberedLifecycleHome {
            released: false,
            has_receipt: false,
        }),
    ] {
        assert_eq!(
            check_numbered_lifecycle(lease.observe(), unavailable, true, || panic!(
                "read unavailable Home status"
            )),
            invalid,
        );
    }
    let changes: [fn(&mut ActiveOpLease); 7] = [
        |lease| lease.op_id = "\u{2003}".into(),
        |lease: &mut ActiveOpLease| lease.op_id.push('é'),
        |lease: &mut ActiveOpLease| lease.op_id = "valid\u{9f}".into(),
        |lease: &mut ActiveOpLease| lease.owner_member = "\u{2003}".into(),
        |lease: &mut ActiveOpLease| lease.op_fence = 0,
        |lease: &mut ActiveOpLease| lease.deadline_at_ms = 0,
        |lease: &mut ActiveOpLease| lease.lease_until_ms = 0,
    ];
    for change in changes {
        let mut wrong = lease.clone();
        change(&mut wrong);
        assert_eq!(
            check_numbered_lifecycle(wrong.observe(), home, true, || panic!(
                "read invalid lease status"
            )),
            invalid,
        );
    }
}

#[test]
fn home_recovery_keeps_the_retained_attachment_and_recorded_generation() {
    let invalid = Err(SandboxModelError::InvalidValue {
        field: "sandbox.home_recovery",
    });
    let unexpected = |_: &str| panic!("called the provider without eligible Home custody");
    assert_eq!(
        select_home_recovery_source(None, 0, None, unexpected),
        Ok(None)
    );
    assert_eq!(
        select_home_recovery_source(Some(None), 5, Some(3), unexpected),
        invalid
    );
    assert_eq!(
        select_home_recovery_source(Some(Some("stored")), 0, Some(3), unexpected),
        invalid
    );
    let attachment = Some(Some(("stored-request", "stored-receipt")));
    assert_eq!(
        select_home_recovery_source(attachment, 5, Some(3), |_| None),
        invalid
    );
    for (suspended, expected) in [(None, 5), (Some(3), 3), (Some(0), 0), (Some(7), 7)] {
        let source = select_home_recovery_source(attachment, 5, suspended, |(request, receipt)| {
            assert_eq!(request, "stored-request");
            assert_eq!(receipt, "stored-receipt");
            Some("kept-provider-identity".into())
        });
        assert_eq!(
            source,
            Ok(Some(("kept-provider-identity".into(), expected)))
        );
    }
}

#[test]
fn cancellation_clears_six_fields_and_is_idempotent() {
    let mut failed = Some(11u64);
    let mut unpublished = Some(Box::new("unpublished"));
    let mut attempted = true;
    let mut recovery = Some(Box::new("retained recovery"));
    let mut provision = Some(14u32);
    let mut notice = Some("paused".to_owned());

    for _ in 0..2 {
        clear_cancelled_operation(
            &mut failed,
            &mut unpublished,
            &mut attempted,
            &mut recovery,
            &mut provision,
            &mut notice,
        );
        assert_eq!(failed, None);
        assert_eq!(unpublished, None);
        assert!(!attempted);
        assert_eq!(recovery, None);
        assert_eq!(provision, None);
        assert_eq!(notice, None);
    }
}

#[test]
fn numbered_lease_and_recovery_attempt_follow_the_actual_kind() {
    use MajorOpKind::*;
    let admitted = [PauseSandbox, ReviveSandbox, UpdateSandboxImage];
    assert!(lifecycle_numbered_lease(None).is_none());
    for kind in [
        ClaimPreparedSandbox,
        ProvisionSandbox,
        CreateWorkspace,
        RemoveWorkspace,
        StartAgent,
        Turn,
        StopAgent,
        RestartAgent,
        DeleteAgent,
        PauseSandbox,
        ReviveSandbox,
        UpdateSandboxImage,
        RetireSandbox,
    ] {
        let lease =
            ActiveOpLease::successor(None, "operation".into(), kind, "owner".into(), 1).unwrap();
        let numbered = lifecycle_numbered_lease(Some(&lease));
        assert_eq!(numbered.is_some(), admitted.contains(&kind));
        if let Some(numbered) = numbered {
            assert!(std::ptr::eq(numbered, &lease));
        }
        assert!(!recovery_attempt_is_unowned(false, Some(kind)));
        assert_eq!(
            recovery_attempt_is_unowned(true, Some(kind)),
            kind != UpdateSandboxImage
        );
    }
    assert!(!recovery_attempt_is_unowned(false, None));
    assert!(recovery_attempt_is_unowned(true, None));

    use SandboxStatus::*;
    for status in [Provisioning, Active, Paused, Retiring, Failed, Retired] {
        assert!(!lifecycle_requires_numbered_lease(status));
    }
    for status in [Pausing, Reviving, Rotating] {
        assert!(lifecycle_requires_numbered_lease(status));
    }
}

#[test]
fn a_failed_update_checks_the_status_only_when_recorded() {
    assert!(!failed_update_is_invalid(None, || panic!(
        "read status for an unfinished update"
    )));
    assert!(failed_update_is_invalid(Some("failed at"), || {
        SandboxStatus::Rotating
    }));
    assert!(!failed_update_is_invalid(Some("failed at"), || {
        SandboxStatus::Failed
    }));
    assert!(!failed_update_is_invalid(Some("failed at"), || {
        SandboxStatus::Paused
    }));
}

mod sandbox_support;

#[test]
fn the_retained_record_keeps_validation_order() {
    let mut sandbox = sandbox_support::sandbox();
    let invalid = Err(SandboxModelError::InvalidValue {
        field: "sandbox.lifecycle",
    });
    assert_eq!(sandbox.lifecycle.validate(&sandbox), Ok(()));

    sandbox.lifecycle.unpublished_recovery_attempted = true;
    assert_eq!(sandbox.lifecycle.validate(&sandbox), invalid);
    sandbox.lifecycle.unpublished_recovery_attempted = false;

    sandbox.status = SandboxStatus::Rotating;
    assert_eq!(sandbox.lifecycle.validate(&sandbox), invalid);
    sandbox.lifecycle.op_lease = Some(
        ActiveOpLease::successor(
            None,
            "retire".into(),
            MajorOpKind::RetireSandbox,
            "owner".into(),
            1,
        )
        .unwrap(),
    );
    assert_eq!(sandbox.lifecycle.validate(&sandbox), invalid);

    sandbox.lifecycle.op_lease = Some(
        ActiveOpLease::successor(
            None,
            "update".into(),
            MajorOpKind::UpdateSandboxImage,
            "owner".into(),
            1,
        )
        .unwrap(),
    );
    assert_eq!(sandbox.lifecycle.validate(&sandbox), Ok(()));
    sandbox.lifecycle.unpublished_recovery_attempted = true;
    assert_eq!(sandbox.lifecycle.validate(&sandbox), Ok(()));
    sandbox.lifecycle.home.as_mut().unwrap().receipt = None;
    assert_eq!(sandbox.lifecycle.validate(&sandbox), invalid);
}

#[test]
fn lifecycle_authority_checks_the_retained_completion_stamp() {
    assert!(lifecycle_authority_is_invalid(0, None));
    assert!(lifecycle_authority_is_invalid(
        0,
        Some("1970-01-01T00:00:00Z")
    ));
    assert!(!lifecycle_authority_is_invalid(1, None));
    assert!(!lifecycle_authority_is_invalid(
        1,
        Some("1970-01-01T00:00:00Z")
    ));
    assert!(lifecycle_authority_is_invalid(
        1,
        Some("1969-12-31T23:59:59Z")
    ));
    assert!(lifecycle_authority_is_invalid(
        1,
        Some("2026-02-30T00:00:00Z")
    ));
    assert!(lifecycle_authority_is_invalid(
        1,
        Some("2026-01-01T00:00:00+00:00")
    ));

    let mut sandbox = sandbox_support::sandbox();
    let invalid = Err(SandboxModelError::InvalidValue {
        field: "sandbox.lifecycle",
    });
    sandbox.lifecycle.checkpoint_capture_completed_at = Some("1970-01-01T00:00:00Z".into());
    assert_eq!(sandbox.lifecycle.validate(&sandbox), Ok(()));
    sandbox.lifecycle.next_authority = 0;
    assert_eq!(sandbox.lifecycle.validate(&sandbox), invalid);
    sandbox.lifecycle.next_authority = 1;
    sandbox.lifecycle.checkpoint_capture_completed_at = Some("2000-00-01T00:00:00Z".into());
    assert_eq!(sandbox.lifecycle.validate(&sandbox), invalid);
}

#[test]
fn paused_metadata_requires_the_exact_status_and_evidence() {
    use SandboxStatus::*;
    assert!(!paused_notice_status_is_invalid(None, || panic!(
        "read status with no notice"
    )));
    for status in [Pausing, Paused, Reviving, Rotating] {
        assert!(!paused_notice_status_is_invalid(Some("pause"), || status));
    }
    for status in [Provisioning, Active, Retiring, Failed, Retired] {
        assert!(paused_notice_status_is_invalid(Some("pause"), || status));
    }
    for status in [
        Provisioning,
        Active,
        Pausing,
        Paused,
        Reviving,
        Rotating,
        Retiring,
        Failed,
        Retired,
    ] {
        for has_checkpoint in [false, true] {
            for has_recovery in [false, true] {
                assert_eq!(
                    paused_evidence_is_missing(status, has_checkpoint, has_recovery),
                    status == Paused && !has_checkpoint && !has_recovery
                );
            }
        }
    }
    let mut sandbox = sandbox_support::sandbox();
    sandbox.lifecycle.paused_notice = Some("paused".into());
    assert_eq!(
        sandbox.lifecycle.validate(&sandbox),
        Err(SandboxModelError::InvalidValue {
            field: "sandbox.lifecycle",
        })
    );
}

#[test]
fn home_recovery_context_checks_its_original_operation_and_pause() {
    let unexpected = || panic!("read status for a numbered operation");
    for kind in [
        MajorOpKind::PauseSandbox,
        MajorOpKind::ReviveSandbox,
        MajorOpKind::UpdateSandboxImage,
    ] {
        for interrupted in [false, true] {
            for unpublished in [false, true] {
                for attempted in [false, true] {
                    assert!(!home_recovery_context_is_invalid(
                        Some(kind),
                        interrupted,
                        unpublished,
                        attempted,
                        false,
                        unexpected
                    ));
                    assert_eq!(
                        home_recovery_context_is_invalid(
                            Some(kind),
                            interrupted,
                            unpublished,
                            attempted,
                            true,
                            unexpected
                        ),
                        match kind {
                            MajorOpKind::ReviveSandbox => !interrupted,
                            MajorOpKind::UpdateSandboxImage => !unpublished && !attempted,
                            _ => true,
                        }
                    );
                }
            }
        }
    }

    let mut sandbox = sandbox_support::sandbox();
    let recovery = sandbox.lifecycle.select_home_recovery().unwrap().unwrap();
    let mut wrong = recovery.clone();
    wrong.home_identity.clear();
    sandbox.lifecycle.home_recovery = Some(wrong);
    assert_eq!(
        sandbox.lifecycle.validate(&sandbox),
        Err(SandboxModelError::InvalidValue {
            field: "sandbox.home_recovery"
        })
    );
    let invalid = Err(SandboxModelError::InvalidValue {
        field: "sandbox.lifecycle",
    });
    sandbox.lifecycle.home_recovery = Some(recovery);
    assert_eq!(sandbox.lifecycle.validate(&sandbox), invalid);
    sandbox.status = SandboxStatus::Paused;
    assert_eq!(sandbox.lifecycle.validate(&sandbox), Ok(()));
    sandbox
        .lifecycle
        .home_recovery
        .as_mut()
        .unwrap()
        .resume_pause =
        Some(cma_sandbox_domain::home_recovery_records::SandboxRecoveryPause { notice: None });
    assert_eq!(sandbox.lifecycle.validate(&sandbox), invalid);
}

#[test]
fn home_release_and_runtime_attachment_preserve_custody_order() {
    use SandboxStatus::*;

    let unexpected_status = || panic!("read a second status after custody was decided");
    let unexpected_runtime = || panic!("read runtime outside the Failed release branch");
    assert!(released_home_is_allowed(
        Retiring,
        true,
        true,
        unexpected_status,
        unexpected_runtime
    ));
    assert!(released_home_is_allowed(
        Retired,
        true,
        true,
        unexpected_status,
        unexpected_runtime
    ));
    assert!(!released_home_is_allowed(
        Active,
        false,
        false,
        || Active,
        unexpected_runtime
    ));
    for has_receipt in [false, true] {
        for has_native_pool in [false, true] {
            for runtime_absent in [false, true] {
                assert_eq!(
                    released_home_is_allowed(
                        Failed,
                        has_receipt,
                        has_native_pool,
                        || Failed,
                        || runtime_absent
                    ),
                    !has_receipt && !has_native_pool && runtime_absent,
                );
            }
        }
    }

    let unexpected_attachment = || panic!("looked up a Home attachment without a runtime");
    assert!(retained_home_custody_is_invalid(
        true,
        false,
        false,
        || true,
        unexpected_status
    ));
    assert!(retained_home_custody_is_invalid(
        false,
        true,
        false,
        unexpected_attachment,
        unexpected_status
    ));
    assert!(retained_home_custody_is_invalid(
        false,
        false,
        true,
        unexpected_attachment,
        || Retired
    ));
    assert!(!retained_home_custody_is_invalid(
        false,
        true,
        true,
        unexpected_attachment,
        || Retired
    ));

    let mut sandbox = sandbox_support::sandbox();
    let invalid = Err(SandboxModelError::InvalidValue {
        field: "sandbox.lifecycle",
    });
    let invalid_home = Err(SandboxModelError::InvalidValue {
        field: "sandbox.home",
    });
    sandbox.lifecycle.home.as_mut().unwrap().receipt = None;
    assert_eq!(sandbox.lifecycle.validate(&sandbox), invalid);
    sandbox.lifecycle.home.as_mut().unwrap().request.sandbox_id = "different-sandbox".into();
    assert_eq!(sandbox.lifecycle.validate(&sandbox), invalid_home);

    let mut sandbox = sandbox_support::sandbox();
    sandbox.status = Failed;
    sandbox.runtime = None;
    sandbox.lifecycle.home.as_mut().unwrap().released = true;
    assert_eq!(sandbox.lifecycle.validate(&sandbox), invalid);
    sandbox.lifecycle.home.as_mut().unwrap().receipt = None;
    assert_eq!(sandbox.lifecycle.validate(&sandbox), Ok(()));
    sandbox.status = Retired;
    assert_eq!(sandbox.lifecycle.validate(&sandbox), Ok(()));
    sandbox.lifecycle.home.as_mut().unwrap().released = false;
    assert_eq!(sandbox.lifecycle.validate(&sandbox), invalid);
}

#[test]
fn retained_sources_stop_at_the_exact_first_refusal() {
    use std::cell::RefCell;

    let fields = [
        "sandbox.home_restore",
        "sandbox.retirement_archive",
        "sandbox.runtime_image_origin",
        "sandbox.custom_runtime",
        "sandbox.suspended_runtime",
    ];
    for failed in 0..=fields.len() {
        let visited = RefCell::new(Vec::new());
        let observe = |step| {
            visited.borrow_mut().push(step);
            if step == failed {
                Err(SandboxModelError::InvalidValue {
                    field: fields[step],
                })
            } else {
                Ok(())
            }
        };
        let result = validate_lifecycle_sources(
            || observe(0),
            || observe(1),
            || observe(2),
            || observe(3),
            || observe(4),
        );
        let expected = fields.get(failed).map_or(Ok(()), |field| {
            Err(SandboxModelError::InvalidValue { field })
        });
        assert_eq!(result, expected);
        assert_eq!(
            visited.into_inner(),
            (0..=failed.min(4)).collect::<Vec<_>>()
        );
    }

    use cma_sandbox_domain::home_restore_records::SandboxSupersededHome;
    use cma_sandbox_domain::retirement_archive_record::RetirementArchiveRequirement;

    let mut sandbox = sandbox_support::sandbox();
    sandbox.lifecycle.trigger_machine_image = Some("machine".into());
    sandbox.lifecycle.retirement_archive = Some(RetirementArchiveRequirement {
        format: 0,
        operation_id: String::new(),
        plan_sha256: String::new(),
        source_sha256: String::new(),
        exclusion_sha256: String::new(),
        verified: None,
    });
    let mut original_home = sandbox.lifecycle.home.as_ref().unwrap().clone();
    original_home.receipt = None;
    sandbox
        .lifecycle
        .superseded_homes
        .push(SandboxSupersededHome {
            restore_id: "restore".into(),
            home: original_home,
            home_identity: "previous".into(),
            source_generation: 1,
            superseded_at: sandbox_support::CREATED.into(),
        });
    assert_eq!(
        sandbox.lifecycle.validate(&sandbox),
        Err(SandboxModelError::InvalidValue {
            field: "sandbox.home_restore"
        }),
    );
    sandbox.lifecycle.superseded_homes.clear();
    assert_eq!(
        sandbox.lifecycle.validate(&sandbox),
        Err(SandboxModelError::InvalidValue {
            field: "permanent retirement archive requirement is invalid or held",
        }),
    );
    sandbox.lifecycle.retirement_archive = None;
    assert_eq!(
        sandbox.lifecycle.validate(&sandbox),
        Err(SandboxModelError::InvalidValue {
            field: "sandbox.trigger_machine_image"
        }),
    );
}

#[test]
fn retained_recovery_refuses_before_attempt_ownership_and_update() {
    use cma_sandbox_domain::failed_provision_record::SandboxFailedRuntimeProvision;
    use cma_sandbox_domain::home_recovery_records::SandboxHomeRecovery;
    use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};
    use cma_sandbox_domain::runtime_reservation::SandboxRuntimeProvisionReservation;
    use cma_sandbox_domain::runtime_update_records::SandboxRuntimeUpdateState;
    use cma_types::SubjectId;

    let mut sandbox = sandbox_support::sandbox();
    let at = sandbox_support::UPDATED;
    let admitted_ms = i64::try_from(cma_types::seconds_from_rfc3339(at).unwrap()).unwrap() * 1_000;
    let operation = ActiveOpLease::successor(
        None,
        "failed".into(),
        MajorOpKind::ReviveSandbox,
        "worker".into(),
        admitted_ms,
    )
    .unwrap();
    sandbox.lifecycle.failed_provision = Some(Box::new(SandboxFailedRuntimeProvision {
        owner: SubjectId::new("foreign"),
        reservation: SandboxRuntimeProvisionReservation {
            operation_id: operation.op_id.clone(),
            generation: 2,
        },
        operation,
        source: sandbox.runtime.as_ref().unwrap().clone(),
        home: SandboxHomeRecovery {
            home_identity: "foreign".into(),
            source_generation: 1,
            resume_pause: None,
        },
    }));
    sandbox.lifecycle.unpublished_recovery_attempted = true;
    sandbox.lifecycle.runtime_update = Some(SandboxRuntimeUpdateState {
        checked_at: String::new(),
        observed_version: "image".into(),
        request: None,
    });
    let expected = |field| Err(SandboxModelError::InvalidValue { field });
    assert_eq!(
        sandbox.lifecycle.validate(&sandbox),
        expected("sandbox.home_recovery")
    );
    sandbox.lifecycle.failed_provision = None;
    assert_eq!(
        sandbox.lifecycle.validate(&sandbox),
        expected("sandbox.lifecycle")
    );
    sandbox.lifecycle.unpublished_recovery_attempted = false;
    assert_eq!(
        sandbox.lifecycle.validate(&sandbox),
        expected("sandbox.runtime_update")
    );
}

#[test]
fn retained_update_refusals_precede_interruption_validation() {
    use cma_sandbox_contract::runtime_startup_policy::RetainedStartupPolicyPredecessor;
    use cma_sandbox_domain::interruption::{SandboxInterruption, SandboxInterruptionCause};
    use cma_sandbox_domain::retained_runtime_records::{
        RetainedRuntimeTransition, RetainedRuntimeTransitionRequest,
    };
    use cma_sandbox_domain::runtime_update_records::{
        SandboxRuntimeUpdateRequest, SandboxRuntimeUpdateState,
    };
    use cma_sandbox_domain::typed_failure::TypedFailure;

    let mut sandbox = sandbox_support::sandbox();
    let at = sandbox_support::UPDATED;
    sandbox.status = SandboxStatus::Rotating;
    sandbox.lifecycle.op_lease = Some(
        ActiveOpLease::successor(
            None,
            "rotate".into(),
            MajorOpKind::UpdateSandboxImage,
            "worker".into(),
            1,
        )
        .unwrap(),
    );
    sandbox.lifecycle.interruption = Some(SandboxInterruption {
        cause: SandboxInterruptionCause::RuntimeUnavailable,
        detected_at: at.into(),
        memory_limit_mib: 0,
    });
    sandbox.lifecycle.runtime_update = Some(SandboxRuntimeUpdateState {
        checked_at: "invalid".into(),
        observed_version: "old-image".into(),
        request: Some(SandboxRuntimeUpdateRequest {
            target_version: "new-image".into(),
            requested_at: at.into(),
            automatic: false,
            started_at: Some(at.into()),
            completed_at: None,
            failed_at: Some(at.into()),
            failure: Some(TypedFailure {
                class: "runtime".into(),
                detail: "update failed".into(),
            }),
            retained_transition: Some(Box::new(RetainedRuntimeTransition {
                request: RetainedRuntimeTransitionRequest {
                    sandbox_id: sandbox.id.clone(),
                    owner: sandbox.owner.clone(),
                    expected_revision: sandbox.revision,
                    grant_id: "grant".into(),
                    policy_revision: 1,
                    predecessor: RetainedStartupPolicyPredecessor {
                        uid: "uid".into(),
                        resource_version: "1".into(),
                        request_sha256: "a".repeat(64),
                        home_identity: "home".into(),
                        image: "old-image".into(),
                        generation: 0,
                        journal_recovery: false,
                    },
                    target_image: "new-image".into(),
                    target_config_digest: "b".repeat(64),
                    journal_recovery: false,
                },
                successor_generation: 1,
                operation_id: "rotate".into(),
            })),
        }),
    });
    let expected = |field| Err(SandboxModelError::InvalidValue { field });
    assert_eq!(
        sandbox.lifecycle.validate(&sandbox),
        expected("sandbox.runtime_update")
    );
    sandbox
        .lifecycle
        .runtime_update
        .as_mut()
        .unwrap()
        .checked_at = at.into();
    assert_eq!(
        sandbox.lifecycle.validate(&sandbox),
        expected("sandbox.lifecycle")
    );
    sandbox.status = SandboxStatus::Active;
    assert_eq!(
        sandbox.lifecycle.validate(&sandbox),
        expected("sandbox.retained_runtime_transition")
    );
    let update = sandbox.lifecycle.runtime_update.as_mut().unwrap();
    update
        .request
        .as_mut()
        .unwrap()
        .retained_transition
        .as_mut()
        .unwrap()
        .request
        .expected_revision -= 1;
    assert_eq!(
        sandbox.lifecycle.validate(&sandbox),
        expected("sandbox.interruption")
    );
    sandbox.lifecycle.interruption = None;
    assert_eq!(sandbox.lifecycle.validate(&sandbox), Ok(()));
}

#[test]
fn retained_interruption_and_checkpoint_refuse_before_home_recovery() {
    use cma_runtime_wire::home_snapshot::HomeSnapshotRequest;
    use cma_sandbox_domain::background_checkpoint_records::{
        BackgroundCheckpointWork, SandboxBackgroundCheckpoint, SandboxBackgroundCheckpointPlan,
    };
    use cma_sandbox_domain::home_recovery_records::SandboxHomeRecovery;
    use cma_sandbox_domain::interruption::{SandboxInterruption, SandboxInterruptionCause};

    let mut sandbox = sandbox_support::sandbox();
    let at = sandbox_support::UPDATED;
    let home = sandbox
        .lifecycle
        .home
        .as_ref()
        .unwrap()
        .attachment()
        .unwrap();
    sandbox.lifecycle.interruption = Some(SandboxInterruption {
        cause: SandboxInterruptionCause::RuntimeUnavailable,
        detected_at: at.into(),
        memory_limit_mib: 0,
    });
    sandbox.lifecycle.background_checkpoint = Some(Box::new(SandboxBackgroundCheckpoint {
        plan: SandboxBackgroundCheckpointPlan {
            snapshot: HomeSnapshotRequest {
                capture_id: "fixture-capture".into(),
                epoch: 1,
                home,
                snapshot_class: "test".into(),
            },
            runtime: sandbox.runtime.as_ref().unwrap().clone(),
            conversations: Vec::new(),
            image: "test".into(),
        },
        progress: Default::default(),
        started_at: at.into(),
        work: BackgroundCheckpointWork::new(at.into()),
    }));
    sandbox.lifecycle.home_recovery = Some(Box::new(SandboxHomeRecovery {
        home_identity: "foreign-home".into(),
        source_generation: 1,
        resume_pause: None,
    }));
    let expected = |field| Err(SandboxModelError::InvalidValue { field });
    assert_eq!(
        sandbox.lifecycle.validate(&sandbox),
        expected("sandbox.interruption")
    );
    sandbox.lifecycle.interruption = None;
    assert_eq!(
        sandbox.lifecycle.validate(&sandbox),
        expected("sandbox.background_checkpoint")
    );
    sandbox.lifecycle.background_checkpoint = None;
    assert_eq!(
        sandbox.lifecycle.validate(&sandbox),
        expected("sandbox.home_recovery")
    );
    sandbox.lifecycle.home_recovery = None;
    assert_eq!(sandbox.lifecycle.validate(&sandbox), Ok(()));
}

#[test]
fn lifecycle_home_and_final_checks_keep_their_refusal_order() {
    use cma_runtime_wire::checkpoint::{CheckpointReceipt, WriterState};
    use cma_sandbox_domain::checkpoint::SandboxCheckpointRef;

    let mut sandbox = sandbox_support::sandbox();
    let home = sandbox.lifecycle.home.as_mut().unwrap();
    let sandbox_id = std::mem::replace(&mut home.request.sandbox_id, "another-sandbox".into());
    let checkpoint = SandboxCheckpointRef::seal(
        &CheckpointReceipt {
            epoch: 1,
            object_reference: "fixture-checkpoint".into(),
            sha256: "b".repeat(64),
            writers: WriterState::Held,
        },
        &[],
        sandbox_support::UPDATED,
    )
    .unwrap();
    sandbox.lifecycle.next_authority = 0;
    sandbox.lifecycle.checkpoints.previous = Some(checkpoint.clone());
    sandbox.lifecycle.rotation.rotations = 1;
    sandbox.lifecycle.paused_notice = Some("waiting".into());

    let invalid = |field| Err(SandboxModelError::InvalidValue { field });
    assert_eq!(
        sandbox.lifecycle.validate(&sandbox),
        invalid("sandbox.home")
    );
    sandbox.lifecycle.home.as_mut().unwrap().request.sandbox_id = sandbox_id;
    assert_eq!(
        sandbox.lifecycle.validate(&sandbox),
        invalid("sandbox.lifecycle")
    );
    sandbox.lifecycle.next_authority = 1;
    assert_eq!(
        sandbox.lifecycle.validate(&sandbox),
        invalid("sandbox.checkpoint")
    );
    sandbox.lifecycle.checkpoints.previous = None;
    assert_eq!(
        sandbox.lifecycle.validate(&sandbox),
        invalid("sandbox.rotation.accounting"),
    );
    sandbox.lifecycle.rotation.rotations = 0;
    assert_eq!(
        sandbox.lifecycle.validate(&sandbox),
        invalid("sandbox.lifecycle")
    );
    sandbox.lifecycle.paused_notice = None;
    assert_eq!(sandbox.lifecycle.validate(&sandbox), Ok(()));

    sandbox.status = SandboxStatus::Paused;
    sandbox.runtime = None;
    assert_eq!(
        sandbox.lifecycle.validate(&sandbox),
        invalid("sandbox.lifecycle")
    );
    sandbox.lifecycle.checkpoints.latest = Some(checkpoint);
    sandbox.lifecycle.paused_notice = Some("waiting\n".into());
    assert_eq!(
        sandbox.lifecycle.validate(&sandbox),
        invalid("sandbox.lifecycle")
    );
    sandbox.lifecycle.paused_notice = Some("waiting".into());
    assert_eq!(sandbox.lifecycle.validate(&sandbox), Ok(()));
}

#[test]
fn lifecycle_metadata_refuses_the_first_invalid_stage() {
    use cma_sandbox_domain::failed_provision_record::SandboxFailedRuntimeProvision;
    use cma_sandbox_domain::home_recovery_records::SandboxHomeRecovery;
    use cma_sandbox_domain::home_restore_records::SandboxSupersededHome;
    use cma_sandbox_domain::interruption::{SandboxInterruption, SandboxInterruptionCause};
    use cma_sandbox_domain::runtime_reservation::SandboxRuntimeProvisionReservation;
    use cma_sandbox_domain::runtime_update_records::SandboxRuntimeUpdateState;
    use cma_types::SubjectId;

    let mut sandbox = sandbox_support::sandbox();
    sandbox.status = SandboxStatus::Rotating;
    let at = sandbox_support::UPDATED;
    let mut superseded = sandbox.lifecycle.home.as_ref().unwrap().clone();
    superseded.receipt = None;
    sandbox
        .lifecycle
        .superseded_homes
        .push(SandboxSupersededHome {
            restore_id: "restore".into(),
            home: superseded,
            home_identity: "previous".into(),
            source_generation: 1,
            superseded_at: at.into(),
        });
    let operation = ActiveOpLease::successor(
        None,
        "failed".into(),
        MajorOpKind::ReviveSandbox,
        "worker".into(),
        1,
    )
    .unwrap();
    sandbox.lifecycle.failed_provision = Some(Box::new(SandboxFailedRuntimeProvision {
        owner: SubjectId::new("foreign"),
        reservation: SandboxRuntimeProvisionReservation {
            operation_id: operation.op_id.clone(),
            generation: 2,
        },
        operation,
        source: sandbox.runtime.as_ref().unwrap().clone(),
        home: SandboxHomeRecovery {
            home_identity: "foreign".into(),
            source_generation: 1,
            resume_pause: None,
        },
    }));
    sandbox.lifecycle.runtime_update = Some(SandboxRuntimeUpdateState {
        checked_at: String::new(),
        observed_version: "image".into(),
        request: None,
    });
    sandbox.lifecycle.interruption = Some(SandboxInterruption {
        cause: SandboxInterruptionCause::RuntimeUnavailable,
        detected_at: at.into(),
        memory_limit_mib: 0,
    });
    sandbox.lifecycle.next_authority = 0;

    let invalid = |field| Err(SandboxModelError::InvalidValue { field });
    assert_eq!(
        sandbox.lifecycle.validate(&sandbox),
        invalid("sandbox.lifecycle")
    );
    sandbox.status = SandboxStatus::Active;
    assert_eq!(
        sandbox.lifecycle.validate(&sandbox),
        invalid("sandbox.home_restore")
    );
    sandbox.lifecycle.superseded_homes.clear();
    assert_eq!(
        sandbox.lifecycle.validate(&sandbox),
        invalid("sandbox.home_recovery")
    );
    sandbox.lifecycle.failed_provision = None;
    assert_eq!(
        sandbox.lifecycle.validate(&sandbox),
        invalid("sandbox.runtime_update")
    );
    sandbox.lifecycle.runtime_update = None;
    assert_eq!(
        sandbox.lifecycle.validate(&sandbox),
        invalid("sandbox.interruption")
    );
    sandbox.lifecycle.interruption = None;
    assert_eq!(
        sandbox.lifecycle.validate(&sandbox),
        invalid("sandbox.lifecycle")
    );
    sandbox.lifecycle.next_authority = 1;
    assert_eq!(sandbox.lifecycle.validate(&sandbox), Ok(()));
}

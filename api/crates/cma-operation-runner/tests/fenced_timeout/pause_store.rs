use cma_operation_runner::fenced_timeout::{
    pause_store_rules::*, revive_rules::ForwardPublication, Confirmed, OperationContext,
    OperationResource, QuiescenceAuthority, QuiescenceEvidence, QuiescenceProof, QuiescenceTarget,
    RollbackCause,
};
use cma_sandbox_domain::{
    lease::{ActiveOpLease, MajorOpKind, OpExecPhase},
    runtime_binding::RuntimeBinding,
    status::{AgentStatus, SandboxStatus},
};
use cma_types::SandboxId;

fn context() -> OperationContext {
    let mut lease = ActiveOpLease::successor(
        None,
        "operation".into(),
        MajorOpKind::PauseSandbox,
        "member".into(),
        0,
    )
    .unwrap();
    lease.lease_until_ms = 2_000;
    lease.deadline_at_ms = 5_000;
    OperationContext {
        sandbox_id: SandboxId("sandbox".into()),
        resource: OperationResource::Sandbox,
        lease,
        owner_epoch: 3,
        runtime_generation: 8,
        attempt: 0,
        quiescence_target: QuiescenceTarget::RetainedRuntime {
            runtime_id: "runtime".into(),
            boot_id: "boot".into(),
            home_identity: "home".into(),
        },
    }
}

#[test]
fn pause_claims_require_current_row_and_original_marker() {
    let requested = context();
    let lease = &requested.lease;
    assert_eq!(
        pause_claim_request("", SandboxStatus::Active, None),
        PauseClaimRequest::InvalidMember
    );
    assert_eq!(
        pause_claim_request("member", SandboxStatus::Active, Some(lease)),
        PauseClaimRequest::InvalidPause
    );
    assert_eq!(
        pause_claim_request("member", SandboxStatus::Pausing, Some(lease)),
        PauseClaimRequest::Read(lease)
    );
    assert_eq!(
        pause_claim_read(lease, None, 7u64, 7u64, |_, _| panic!(
            "missing row must not compare"
        )),
        PauseClaimRead::Superseded
    );
    assert_eq!(
        pause_claim_read(
            lease,
            Some(lease),
            7u64,
            8u64,
            |expected, observed| expected == observed
        ),
        PauseClaimRead::Superseded
    );
    assert_eq!(
        pause_claim_read(
            lease,
            Some(lease),
            7u64,
            7u64,
            |expected, observed| expected == observed
        ),
        PauseClaimRead::SampleClock(lease)
    );
    let mut successor = requested.clone();
    successor.lease = lease.reacquire_expired(lease.lease_until_ms).unwrap();
    assert_eq!(
        pause_claim_read(lease, Some(&successor.lease), 7u64, 7u64, |_, _| panic!(
            "stale fence must not compare"
        )),
        PauseClaimRead::StaleFence
    );
    assert!(matches!(
        pause_marker_read(requested.receiver_claim(), Some(&successor.lease), None),
        PauseMarkerRead::StaleFence
    ));
    assert!(matches!(
        pause_marker_read(requested.receiver_claim(), Some(lease), None),
        PauseMarkerRead::Superseded
    ));
    let authority = PauseMarkerAuthority {
        admitted: requested.receiver_claim(),
        lease,
        cause: Some(RollbackCause::EffectRefused),
    };
    assert!(
        matches!(pause_marker_read(requested.receiver_claim(), Some(lease), Some(authority)), PauseMarkerRead::SampleClock { lease: observed, stored_cause: Some(RollbackCause::EffectRefused) } if std::ptr::eq(observed, lease))
    );
    let mut foreign = requested.clone();
    foreign.owner_epoch += 1;
    assert!(matches!(
        pause_marker_read(foreign.receiver_claim(), Some(lease), Some(authority)),
        PauseMarkerRead::Superseded
    ));

    assert_eq!(
        pause_rollback_row(SandboxStatus::Active, Some(&successor.lease), lease),
        PauseRollbackRow::StaleFence
    );
    assert_eq!(
        pause_rollback_row(SandboxStatus::Active, Some(lease), lease),
        PauseRollbackRow::Replay
    );
    assert_eq!(
        pause_rollback_row(SandboxStatus::Pausing, Some(lease), lease),
        PauseRollbackRow::Stage(lease)
    );
    assert_eq!(
        pause_cancel_replay(
            Some((requested.receiver_claim(), RollbackCause::Deadline)),
            requested.receiver_claim(),
            RollbackCause::EffectRefused
        ),
        Confirmed::Superseded
    );
    assert_eq!(
        pause_cancel_replay(
            Some((requested.receiver_claim(), RollbackCause::EffectRefused)),
            requested.receiver_claim(),
            RollbackCause::EffectRefused
        ),
        Confirmed::Replayed(())
    );
    assert_eq!(
        pause_cancel_replay(None, requested.receiver_claim(), RollbackCause::Deadline),
        Confirmed::Superseded
    );

    let cohort = [1u64, 3];
    let home = "home";
    let parking = PauseParkingObservation {
        cohort: &cohort,
        id: &lease.op_id,
        originating_fence: lease.originating_fence(),
    };
    assert_eq!(
        pause_cancel_stage_source(lease, Some(parking), Some(&home)),
        Some((&cohort, &home))
    );
    assert!(pause_cancel_stage_source(
        lease,
        Some(PauseParkingObservation {
            originating_fence: lease.originating_fence() + 1,
            ..parking
        }),
        Some(&home)
    )
    .is_none());
    assert!(pause_cancel_stage_source::<_, &str>(lease, Some(parking), None).is_none());
}

#[test]
fn pause_cancellation_retains_exact_binding_and_evidence() {
    let mut ctx = context();
    let runtime = RuntimeBinding {
        runtime_id: "runtime".into(),
        boot_id: Some("boot".into()),
        runtime_version: "image".into(),
        provision_generation: Some(8),
        bound_at: "bound".into(),
    };
    assert!(pause_forward_write(&ctx));
    assert!(pause_cancel_key(&ctx).is_none());
    assert!(matches!(
        pause_cancel_source(&ctx, "sandbox", SandboxStatus::Pausing, None),
        PauseCancellationSource::NoAction
    ));
    ctx.lease.phase = OpExecPhase::FencingRollback;
    assert!(!pause_forward_write(&ctx));
    assert!(matches!(
        pause_cancel_source(&ctx, "sandbox", SandboxStatus::Pausing, None),
        PauseCancellationSource::ChangedRuntime
    ));
    assert!(matches!(
        pause_cancel_source(&ctx, "foreign", SandboxStatus::Pausing, None),
        PauseCancellationSource::NoAction
    ));
    assert!(
        matches!(pause_cancel_source(&ctx, "sandbox", SandboxStatus::Pausing, Some(&runtime)), PauseCancellationSource::Fence(observed) if std::ptr::eq(observed, &runtime))
    );

    let value = 19u64;
    for (installed, credentials_ready, restore_pending, expected) in [
        (true, true, false, Some(&value)),
        (false, true, false, None),
        (true, false, false, None),
        (true, true, true, None),
    ] {
        assert_eq!(
            pause_serving_status(Some(PauseServingStatus {
                observed: &value,
                installed,
                credentials_ready,
                restore_pending
            })),
            expected
        );
    }
    assert_eq!(pause_serving_status::<u64>(None), None);
    let fields = pause_cancel_key(&ctx).unwrap();
    assert_eq!(fields.resource, ctx.sandbox_id.as_str());
    assert_eq!(fields.operation, ctx.lease.op_id);
    assert_eq!(fields.originating_fence, ctx.lease.originating_fence());
    let key = ctx.quiescence_key();
    let evidence = QuiescenceEvidence::RetainedRuntime {
        authority: QuiescenceAuthority {
            action_key: key.as_str().into(),
            runtime_generation: 8,
            owner_member: "member".into(),
            owner_epoch: 3,
        },
        runtime_id: "runtime".into(),
        boot_id: "boot".into(),
        home_identity: "home".into(),
        suspend_dispatch_closed: true,
        original_runtime_ready: true,
    };
    assert!(pause_cancel_write(&ctx, Some(key.as_str()), &evidence));
    assert!(!pause_cancel_write(&ctx, None, &evidence));
    assert!(!pause_cancel_write(&ctx, Some("foreign"), &evidence));
    let mut wrong_authority = evidence.clone();
    if let QuiescenceEvidence::RetainedRuntime { authority, .. } = &mut wrong_authority {
        authority.owner_epoch += 1;
    }
    assert!(!pause_cancel_write(
        &ctx,
        Some(key.as_str()),
        &wrong_authority
    ));
    let mut unclosed = evidence.clone();
    if let QuiescenceEvidence::RetainedRuntime {
        suspend_dispatch_closed,
        ..
    } = &mut unclosed
    {
        *suspend_dispatch_closed = false;
    }
    assert!(!pause_cancel_write(&ctx, Some(key.as_str()), &unclosed));
    let proof = QuiescenceProof::confirm(&ctx, evidence).unwrap();
    assert!(pause_cancel_write_context(&ctx, &proof));
    ctx.resource = OperationResource::Agent("foreign".into());
    assert!(!pause_cancel_write_context(&ctx, &proof));
}

#[test]
fn pause_publication_preserves_typed_result_and_child_order() {
    assert_eq!(pause_terminal_replay(true), Confirmed::Replayed(()));
    assert_eq!(pause_terminal_replay(false), Confirmed::Superseded);
    assert_eq!(pause_applied_write(Confirmed::Applied(())), Ok(()));
    for disposition in [
        Confirmed::Replayed(()),
        Confirmed::StaleFence,
        Confirmed::Superseded,
    ] {
        assert_eq!(pause_applied_write(disposition), Err(disposition));
        assert_eq!(
            pause_transaction::<_, u64>(Ok(disposition), Some(9)),
            PauseTransaction::Abort(Ok(disposition))
        );
    }
    assert_eq!(
        pause_transaction::<_, u64>(Ok(Confirmed::Applied(())), Some(9)),
        PauseTransaction::Commit(9)
    );
    assert_eq!(
        pause_transaction::<u64, _>(Err(13), Some(9)),
        PauseTransaction::Abort(Err(13))
    );
    assert_eq!(
        pause_transaction::<u64, u64>(Ok(Confirmed::Applied(())), None),
        PauseTransaction::Abort(Ok(Confirmed::Applied(())))
    );
    assert_eq!(pause_release_wake(0, Some(17)), None);
    assert_eq!(pause_release_wake(1, Some(17)), Some(17));
    assert_eq!(pause_release_wake::<u64>(1, None), None);
    assert!(pause_child_cancel(
        "parent",
        "owner",
        "parent",
        "owner",
        AgentStatus::Paused,
        Some(8),
        8,
        false,
        false
    ));
    assert!(!pause_child_cancel(
        "parent",
        "owner",
        "parent",
        "foreign",
        AgentStatus::Paused,
        Some(8),
        8,
        false,
        false
    ));
    assert!(!pause_child_cancel(
        "parent",
        "owner",
        "parent",
        "owner",
        AgentStatus::Paused,
        Some(8),
        8,
        true,
        false
    ));
    let plan = pause_child_partition(&[false, true, false, true]);
    assert_eq!(plan.segmented, [1, 3]);
    assert_eq!(plan.legacy, [0, 2]);
    assert_eq!(
        pause_child_partition(&[]),
        PauseChildPartition {
            segmented: vec![],
            legacy: vec![]
        }
    );
}

#[test]
fn pause_memory_restores_exact_fields_and_journal() {
    let plan = pause_child_restore(true, true, false, 7, 23).unwrap();
    assert_eq!(
        plan,
        PauseChildRestore {
            expected_revision: 7,
            revision: 8,
            sequence: 24,
            set_ready_at: true,
            from: AgentStatus::Paused,
            to: AgentStatus::Ready
        }
    );
    assert!(
        !pause_child_restore(true, true, true, 7, 23)
            .unwrap()
            .set_ready_at
    );
    assert_eq!(
        pause_child_restore(false, true, false, u64::MAX, u64::MAX),
        Err(PauseChildRestoreError::Conversation)
    );
    assert_eq!(
        pause_child_restore(true, true, false, u64::MAX, u64::MAX),
        Err(PauseChildRestoreError::Revision)
    );
    assert_eq!(
        pause_child_restore(true, true, false, 7, u64::MAX),
        Err(PauseChildRestoreError::Sequence)
    );
    assert_eq!(
        pause_cancel_transition(7).unwrap(),
        (8, SandboxStatus::Active)
    );
    assert!(pause_cancel_transition(u64::MAX).is_err());
    let ctx = context();
    let publish = |time| {
        pause_suspend_transition(
            SandboxStatus::Pausing,
            true,
            true,
            Some(&ctx.lease),
            "member",
            ctx.lease.op_fence,
            time,
            7,
        )
    };
    assert_eq!(publish(Some(1)).unwrap(), (8, SandboxStatus::Paused));
    assert!(publish(Some(2)).is_err());
    assert!(publish(None).is_err());
    assert!(pause_lifecycle_route(&Some(ForwardPublication::Pause)));
    assert!(!pause_lifecycle_route(&Some(ForwardPublication::Revive)));
    assert!(!pause_lifecycle_route(&None));
    let plan = pause_lifecycle_write(Some(11), Some(7), 7, 8);
    assert_eq!(plan.checkpoint, Some(11));
    assert_eq!(plan.agent, PauseLifecycleRevision::Write);
    assert_eq!(
        pause_lifecycle_write::<u64>(None, Some(7), 7, 9).agent,
        PauseLifecycleRevision::Conflict
    );
    assert_eq!(
        pause_lifecycle_write(Some(11), None, 7, 8).checkpoint,
        Some(11)
    );
    assert_eq!(
        pause_lifecycle_write::<u64>(None, None, 7, 8).agent,
        PauseLifecycleRevision::Missing
    );
    assert_eq!(
        pause_journal_route::<u64>(&[], Some(23)),
        PauseJournalRoute::Empty
    );
    assert_eq!(
        pause_journal_route(&[1], None),
        PauseJournalRoute::ReadLength
    );
    assert_eq!(
        pause_journal_route(&[1], Some(23)),
        PauseJournalRoute::Append(23)
    );
    assert_eq!(pause_observed_pair(Some(1), Some(2)), Some((1, 2)));
    assert_eq!(pause_observed_pair::<u64, u64>(None, Some(2)), None);
}

#[test]
fn pause_preparation_observes_request_and_join_errors() {
    assert_eq!(
        pause_prepare_plan::<u64, u64, u64, u64>(Err(11), Some(Err(12))),
        PausePreparation::Refuse(11)
    );
    assert_eq!(
        pause_prepare_plan::<u64, u64, u64, u64>(Ok(1), None),
        PausePreparation::ReadPermitAndRoster(1)
    );
    assert_eq!(
        pause_prepare_plan::<u64, u64, u64, u64>(Ok(1), Some(Err(12))),
        PausePreparation::Refuse(12)
    );
    assert_eq!(
        pause_prepare_plan::<u64, u64, u64, u64>(Ok(1), Some(Ok((2, 3)))),
        PausePreparation::Prepared {
            request: 1,
            permit: 2,
            agents: 3
        }
    );
    assert!(!pause_stage_ready(false, Some(1)));
    assert!(!pause_stage_ready(true, None));
    assert!(pause_stage_ready(true, Some(1)));
}

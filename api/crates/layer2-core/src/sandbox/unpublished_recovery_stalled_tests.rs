use super::*;
use crate::sandbox::{
    lifecycle::OpExecPhase, next_replacement_runtime_generation, QueuedAgentMessage,
};

pub(super) fn stalled_reopen(revive: bool) -> SandboxUnpublishedRecoverySnapshot {
    let mut held = snapshot(true);
    if revive {
        held.sandbox.status = SandboxStatus::Reviving;
        held.sandbox.lifecycle.rollback_image = None;
    }
    let update = held
        .sandbox
        .lifecycle
        .runtime_update
        .as_mut()
        .unwrap()
        .request
        .as_mut()
        .unwrap();
    update.failure = None;
    if revive {
        update.started_at = None;
    }
    held.sandbox.lifecycle.runtime_generation_high_water = 16;
    let binding = held.sandbox.runtime.as_mut().unwrap();
    binding.provision_generation = Some(16);
    binding.runtime_version = if revive { "image-v1" } else { "image-v2" }.into();
    held.sandbox
        .lifecycle
        .home_recovery
        .as_mut()
        .unwrap()
        .source_generation = 15;
    held.agents[0].conversation.runtime_generation = Some(15);
    held.agents[0].work.receipts.clear();
    held.agents[0]
        .conversation
        .queued_messages
        .push(QueuedAgentMessage::new(1, "retained owner input".into(), NOW.into()).unwrap());
    let kind = if revive {
        MajorOpKind::ReviveSandbox
    } else {
        MajorOpKind::UpdateSandboxImage
    };
    held.sandbox
        .hydrate_operation_lease(Some(recovery_fixture_lease(kind)));
    held.sandbox.work.ready_at = END.into();
    held.sandbox.work.attempts = 4036;
    held.sandbox.validate().unwrap();
    held
}

#[test]
fn retried_reopen_can_be_explicitly_recovered_with_original_home_and_queued_input() {
    for revive in [false, true] {
        let held = stalled_reopen(revive);
        assert!(held.sandbox.unpublished_recovery_candidate());
        assert!(held
            .sandbox
            .runtime_update_request()
            .unwrap()
            .failure
            .is_none());
        let requested = request(held.clone());
        let after = apply_unpublished_runtime_recovery(
            &held,
            &requested,
            recovery_successor(&held.sandbox),
        )
        .unwrap()
        .sandbox;
        assert_eq!(after.status, SandboxStatus::Rotating);
        assert_eq!(after.lifecycle.home, held.sandbox.lifecycle.home);
        assert_eq!(
            after.lifecycle.suspended_runtime.as_deref(),
            held.sandbox.runtime.as_ref()
        );
        assert_eq!(
            after.retained_home_recovery().unwrap().source_generation,
            16
        );
        assert_eq!(after.lifecycle.runtime_generation_high_water, 16);
        assert_eq!(after.admitted_runtime_update_target(), Some("image-v3"));
        assert_ne!(
            after.in_flight_operation().unwrap().op_id,
            held.sandbox.in_flight_operation().unwrap().op_id
        );
        assert_eq!(requested.snapshot.agents, held.agents);
        assert!(after.require_unpublished_runtime_quiescence().is_err());
    }
}

#[test]
fn stalled_reopen_requires_retry_executing_custody_and_exact_runtime() {
    for revive in [false, true] {
        for case in 0..9 {
            let mut held = stalled_reopen(revive);
            match case {
                0 => held.sandbox.work.attempts = 0,
                1 => {
                    held.sandbox.work.next_fence += 1;
                    held.sandbox.work.lease = Some(crate::sandbox::SandboxWorkLease {
                        holder: HOLDER.into(),
                        fence: held.sandbox.work.next_fence - 1,
                        expires_at: "2026-09-05T02:00:00Z".into(),
                    });
                }
                2 => held.sandbox.hydrate_operation_lease(None),
                3 => held.sandbox.runtime = None,
                4 => {
                    let mut lease = held.sandbox.operation_lease().unwrap().clone();
                    lease.phase = OpExecPhase::FencingRollback;
                    held.sandbox.hydrate_operation_lease(Some(lease));
                }
                5 => held.sandbox.runtime.as_mut().unwrap().boot_id = None,
                6 => held.agents[0].conversation.runtime_generation = Some(16),
                7 => held.agents[0].conversation.active_turn = Some(8),
                8 => {
                    held.sandbox
                        .lifecycle
                        .home_recovery
                        .as_mut()
                        .unwrap()
                        .home_identity = "foreign-home".into();
                }
                _ => unreachable!(),
            }
            assert!(held.validate().is_err(), "revive {revive}, case {case}");
        }
    }
}

#[test]
fn automatic_stalled_recovery_cannot_advance_release_or_start_a_queued_update() {
    for revive in [false, true] {
        let held = stalled_reopen(revive);
        let mut requested = request(held.clone());
        requested.automatic = true;
        requested.released_runtime = Some(layer3_adapter::ReleasedRuntime {
            revision: 1,
            agent: "image-v3".into(),
            machine: None,
            lane_revisions: None,
        });
        requested.target_runtime_version = "image-v3".into();
        assert!(apply_unpublished_runtime_recovery(
            &held,
            &requested,
            recovery_successor(&held.sandbox)
        )
        .is_err());

        requested.released_runtime = None;
        requested.target_runtime_version = "image-v2".into();
        if revive {
            assert!(apply_unpublished_runtime_recovery(
                &held,
                &requested,
                recovery_successor(&held.sandbox)
            )
            .is_err());
            continue;
        }
        let after = apply_unpublished_runtime_recovery(
            &held,
            &requested,
            recovery_successor(&held.sandbox),
        )
        .unwrap()
        .sandbox;
        assert_eq!(after.admitted_runtime_update_target(), Some("image-v2"));
        assert!(after.runtime_update_request().unwrap().automatic);
        let mut attempted = held.clone();
        attempted.sandbox.lifecycle.unpublished_recovery_attempted = true;
        attempted.validate().unwrap();
        requested.snapshot = attempted.clone();
        assert!(apply_unpublished_runtime_recovery(
            &attempted,
            &requested,
            recovery_successor(&attempted.sandbox)
        )
        .is_err());
        requested.automatic = false;
        apply_unpublished_runtime_recovery(
            &attempted,
            &requested,
            recovery_successor(&attempted.sandbox),
        )
        .unwrap();
    }
}

#[test]
fn stalled_reopen_never_bypasses_native_source_and_history_proof() {
    let held = stalled_reopen(true);
    for case in 0..6 {
        let mut requested = request(held.clone());
        match case {
            0 => requested.proof.boot_id = None,
            1 => requested.proof.conversations.clear(),
            2 => requested.proof.runtime_generation = 15,
            3 => requested.proof.requires_native_quiescence = false,
            4 => requested.proof.boot_id = Some("f".repeat(32)),
            5 => requested.proof.home_identity = "foreign-home".into(),
            _ => unreachable!(),
        }
        assert!(
            apply_unpublished_runtime_recovery(
                &held,
                &requested,
                recovery_successor(&held.sandbox)
            )
            .is_err(),
            "case {case}"
        );
    }
}

#[test]
fn reopen_worker_claim_after_native_inspection_invalidates_recovery_snapshot() {
    let held = stalled_reopen(true);
    let requested = request(held.clone());
    let mut claimed = held;
    let now_ms = i64::try_from(crate::seconds_from_rfc3339(END).unwrap()).unwrap() * 1000;
    let lease = claimed
        .sandbox
        .in_flight_operation()
        .unwrap()
        .take_over("replacement-worker".into(), now_ms)
        .unwrap();
    claimed.sandbox.hydrate_operation_lease(Some(lease));
    assert!(matches!(
        apply_unpublished_runtime_recovery(
            &claimed,
            &requested,
            recovery_successor(&requested.snapshot.sandbox)
        ),
        Err(SandboxStoreError::Conflict)
    ));
}

#[test]
fn no_agent_stalled_revival_preserves_source_and_reservation_high_water() {
    let held = stalled_revival();
    held.validate().unwrap();
    assert_eq!(held.runtime_generation().unwrap(), 1);
    assert_eq!(held.sandbox.lifecycle.runtime_generation_high_water, 2);
    let mut request = request(held.clone());
    assert!(
        apply_unpublished_runtime_recovery(&held, &request, recovery_successor(&held.sandbox))
            .is_err()
    );
    request.proof.boot_id = None;
    request.proof.runtime_process_absent = true;
    let mut after =
        apply_unpublished_runtime_recovery(&held, &request, recovery_successor(&held.sandbox))
            .unwrap()
            .sandbox;
    assert_eq!(
        after.lifecycle.suspended_runtime,
        held.sandbox.lifecycle.suspended_runtime
    );
    assert_eq!(after.lifecycle.home, held.sandbox.lifecycle.home);
    assert_eq!(after.retained_home_recovery().unwrap().source_generation, 1);
    assert_eq!(after.lifecycle.runtime_generation_high_water, 2);
    assert!(after.lifecycle.runtime_provision.is_none());
    let receipt = quiescence(&after);
    let lease = after.in_flight_operation().unwrap().clone();
    after
        .complete_unpublished_runtime_quiescence(
            receipt,
            &lease.owner_member,
            lease.op_fence,
            NOW.into(),
        )
        .unwrap();
    after.require_unpublished_runtime_quiescence().unwrap();
    after
        .retained_home_recovery()
        .unwrap()
        .validate_for(&after)
        .unwrap();
    assert_eq!(
        next_replacement_runtime_generation(after.lifecycle.runtime_generation_high_water, &[])
            .unwrap(),
        3
    );
}

#[test]
fn stalled_revival_refuses_any_agent_lease_missing_source_or_unproved_absence() {
    let held = stalled_revival();
    for deleted in [false, true] {
        let mut changed = held.clone();
        let mut child = agent("agt_never_ignore", "original", 0);
        if deleted {
            child.status = AgentStatus::Deleted;
        }
        changed.agents.push(child);
        assert!(changed.validate().is_err());
    }
    let mut leased = held.clone();
    leased
        .sandbox
        .work
        .claim(HOLDER.into(), NOW, END.into())
        .unwrap();
    assert!(leased.validate().is_err());
    let mut missing = held.clone();
    missing.sandbox.lifecycle.suspended_runtime = None;
    assert!(missing.validate().is_err());
    let mut request = request(held.clone());
    request.proof.boot_id = None;
    assert!(
        apply_unpublished_runtime_recovery(&held, &request, recovery_successor(&held.sandbox))
            .is_err()
    );
    request.proof.runtime_process_absent = true;
    request.proof.runtime_generation = 2;
    assert!(
        apply_unpublished_runtime_recovery(&held, &request, recovery_successor(&held.sandbox))
            .is_err()
    );
}

#[test]
fn no_agent_receipt_transaction_rechecks_complete_agent_set() {
    use crate::sandbox::store::{
        validate_lifecycle_mutation, SandboxLifecycleAgentScope, SandboxLifecycleMutation,
        SandboxMutationGuard,
    };
    let held = stalled_revival();
    let mut request = request(held.clone());
    request.proof.boot_id = None;
    request.proof.runtime_process_absent = true;
    let current =
        apply_unpublished_runtime_recovery(&held, &request, recovery_successor(&held.sandbox))
            .unwrap()
            .sandbox;
    let lease = current.in_flight_operation().unwrap();
    let receipt = quiescence(&current);
    let mut next = current.clone();
    next.complete_unpublished_runtime_quiescence(
        receipt.clone(),
        &lease.owner_member,
        lease.op_fence,
        NOW.into(),
    )
    .unwrap();
    let mutation = SandboxLifecycleMutation {
        guard: SandboxMutationGuard::capture(&current),
        sandbox: next,
        agents: vec![],
        agent_scope: SandboxLifecycleAgentScope::Touched,
        appended_at: NOW.into(),
        events: vec![SandboxEventKind::RuntimeRecoveryQuiesced {
            receipt: Box::new(receipt),
        }],
    };
    validate_lifecycle_mutation(&current, &[], &mutation).unwrap();
    for deleted in [false, true] {
        let mut added = agent("agt_arrived_after_admission", "old-conversation", 0);
        if deleted {
            added.status = AgentStatus::Deleted;
        }
        assert!(validate_lifecycle_mutation(&current, &[(added, 0)], &mutation).is_err());
    }
}

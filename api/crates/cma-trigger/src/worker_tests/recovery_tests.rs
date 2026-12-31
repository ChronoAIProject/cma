use std::sync::Arc;

use layer2_core::ids::{AgentCommandId, AgentResponseId};
use layer2_core::sandbox::{
    SandboxOrigin, SandboxStatus, TypedFailure, WorkspaceOrigin, WorkspaceStatus,
};
use layer2_core::trigger_domain::{
    LaunchAuthorityClass, LaunchBlockedReason, LaunchEffectKind, LaunchEffectState,
    LaunchFirstMessageCommand, LaunchResolution, LaunchState, LaunchStore, LaunchStoreError,
    ResolvedResource, ServiceRequirement, ServiceRequirementState,
};
use layer2_core::{AgentId, Capability, SandboxId, ServiceId, WorkspaceId};

use crate::LaunchResourceError;

use super::fixtures_tests::{
    reused_resolution, sandbox_resource, stamp, test_worker, time, workspace_resource, Harness,
    WorkerCall,
};

#[tokio::test]
async fn checkpoint_held_child_creation_waits_without_spending_dependency_retries() {
    for start in [3, 5] {
        let harness = Harness::pending();
        for minute in 1..start {
            harness.run(minute).await;
        }
        let sandbox_id = harness.launch().resolution.sandbox.id().unwrap().clone();
        harness.driver.mutate_sandbox(&sandbox_id, |sandbox| {
            sandbox.begin_checkpoint_capture(stamp(start)).unwrap();
        });
        let before = harness.launch();
        let calls = harness.driver.calls().len();
        for minute in start..start + 12 {
            harness.run(minute).await;
            let waiting = harness.launch();
            assert_eq!(waiting.state, before.state);
            assert_eq!(waiting.work.attempts, 0);
            assert!(waiting.work.effect.is_none());
            assert!(waiting.failure.is_none());
            assert!(waiting
                .steps
                .iter()
                .any(|step| step.safe_detail == "Waiting for Sandbox checkpoint"));
        }
        assert_eq!(harness.driver.calls().len(), calls);
        release_checkpoint(&harness, &sandbox_id, start + 12);
        harness.run(start + 12).await;
        assert_eq!(harness.driver.calls().len(), calls + 1);
        assert!(!harness.launch().state.is_terminal());
    }
}

#[tokio::test]
async fn checkpoint_racing_child_admission_preserves_effect_identity_across_wait_and_restart() {
    for (start, kind) in [
        (3, LaunchEffectKind::CreateWorkspace),
        (5, LaunchEffectKind::CreateAgent),
    ] {
        let harness = Harness::pending();
        for minute in 1..start {
            harness.run(minute).await;
        }
        harness.driver.checkpoint_before_next_creation(kind);
        harness.run(start).await;
        let waiting = harness.launch();
        assert_eq!(waiting.work.attempts, 0);
        let effect = waiting.work.effect.unwrap();
        assert_eq!(effect.state, LaunchEffectState::RecoveryRequired);
        let restarted = test_worker(
            Arc::clone(&harness.store),
            Arc::clone(&harness.driver),
            "checkpoint-restarted",
        );
        for minute in start + 1..start + 12 {
            assert!(restarted
                .run_one(&harness.launch_id, time(minute))
                .await
                .unwrap());
            let waiting = harness.launch();
            assert_eq!(waiting.work.attempts, 0);
            let retained = waiting.work.effect.unwrap();
            assert_eq!(retained.state, LaunchEffectState::RecoveryRequired);
            assert_eq!(retained.intent_key, effect.intent_key);
            assert_eq!(retained.attempt, effect.attempt);
        }
        let sandbox_id = harness.launch().resolution.sandbox.id().unwrap().clone();
        release_checkpoint(&harness, &sandbox_id, start + 12);
        assert!(restarted
            .run_one(&harness.launch_id, time(start + 12))
            .await
            .unwrap());
        assert!(harness.launch().work.effect.is_none());
        assert_eq!(
            harness
                .driver
                .calls()
                .iter()
                .filter(|call| call.kind == kind)
                .count(),
            1
        );
    }
}

#[tokio::test]
async fn durable_effect_record_and_checkpoint_are_checked_before_provider_dispatch() {
    let mut harness = Harness::pending();
    let calls = harness.record_worker_calls();
    harness.run(1).await;
    harness.run(2).await;
    let sandbox = harness.launch().resolution.sandbox.id().unwrap().clone();
    calls.lock().unwrap().clear();
    harness.driver.mutate_sandbox(&sandbox, |value| {
        value.begin_checkpoint_capture(stamp(3)).unwrap();
    });
    harness.run(3).await;
    assert_eq!(
        std::mem::take(&mut *calls.lock().unwrap()),
        [WorkerCall::ReadSandbox(sandbox.clone())]
    );
    assert!(harness.launch().work.effect.is_none());
    release_checkpoint(&harness, &sandbox, 4);

    harness.store.refuse_next_executing_commit();
    let result = harness.worker.run_one(&harness.launch_id, time(4)).await;
    assert!(
        matches!(result, Err(crate::worker::LaunchWorkerError::Store(layer2_core::trigger_domain::LaunchStoreError::Unavailable(detail))) if detail == "test refused executing commit")
    );
    assert_eq!(
        std::mem::take(&mut *calls.lock().unwrap()),
        [
            WorkerCall::ReadSandbox(sandbox.clone()),
            WorkerCall::Commit(
                LaunchEffectKind::CreateWorkspace,
                LaunchEffectState::Prepared
            ),
            WorkerCall::Commit(
                LaunchEffectKind::CreateWorkspace,
                LaunchEffectState::Executing
            ),
        ]
    );
    assert_eq!(
        harness.launch().work.effect.unwrap().state,
        LaunchEffectState::Prepared
    );

    harness.run(5).await;
    assert_eq!(
        std::mem::take(&mut *calls.lock().unwrap()),
        [
            WorkerCall::ReadSandbox(sandbox),
            WorkerCall::Commit(
                LaunchEffectKind::CreateWorkspace,
                LaunchEffectState::Executing
            ),
            WorkerCall::Apply(LaunchEffectKind::CreateWorkspace),
            WorkerCall::Commit(
                LaunchEffectKind::CreateWorkspace,
                LaunchEffectState::Applied
            ),
        ]
    );
}

#[tokio::test]
async fn refused_checkpoint_read_halts_before_the_child_effect() {
    let mut harness = Harness::pending();
    let calls = harness.record_worker_calls();
    harness.run(1).await;
    harness.run(2).await;
    let sandbox = harness.launch().resolution.sandbox.id().unwrap().clone();
    calls.lock().unwrap().clear();
    harness
        .driver
        .fail_next_sandbox_read(LaunchResourceError::terminal(
            "checkpoint_read_refused",
            "Checkpoint state could not be read",
        ));

    harness.run(3).await;

    assert_eq!(
        std::mem::take(&mut *calls.lock().unwrap()),
        [
            WorkerCall::ReadSandbox(sandbox),
            WorkerCall::RecordFailure("checkpoint_read_refused".into())
        ],
    );
    let settled = harness.launch();
    assert_eq!(settled.state, LaunchState::FailedTerminal);
    let failure = settled.failure.unwrap();
    assert_eq!(failure.code, "checkpoint_read_refused");
    assert_eq!(failure.safe_detail, "Checkpoint state could not be read");
    assert!(settled.work.effect.is_none());
}

#[tokio::test]
async fn agent_effect_readback_accepts_only_the_admitted_binding_and_its_revision() {
    let kind = LaunchEffectKind::CreateAgent;
    for changed_public_id in [false, true] {
        let mut harness = Harness::pending_with_common_input();
        let calls = harness.record_worker_calls();
        for minute in 1..5 {
            harness.run(minute).await;
        }
        let pending = harness.launch();
        assert_eq!(pending.state, LaunchState::AgentPending);
        let sandbox = pending.resolution.sandbox.id().unwrap().clone();
        let agent_id = AgentId(format!("agt_{}", pending.id));
        let command = LaunchFirstMessageCommand {
            agent_id: agent_id.clone(),
            command_id: AgentCommandId::generate(),
            response_id: AgentResponseId::generate(),
        };
        let admitted = command.clone();
        harness.store.change_next_readback(move |durable| {
            assert_eq!(
                durable.work.effect.as_ref().unwrap().state,
                LaunchEffectState::Executing
            );
            assert!(durable.input_binding_sha256.is_none());
            durable.input_binding_sha256 = Some("d".repeat(64));
            durable.first_message_command = Some(admitted);
            durable.revision += 1;
            if changed_public_id {
                durable.public_id.0 = "pub_foreign_readback".into();
            }
            durable.validate().unwrap();
        });
        calls.lock().unwrap().clear();

        let result = harness.worker.run_one(&harness.launch_id, time(5)).await;
        let mut expected_calls = vec![
            WorkerCall::ReadSandbox(sandbox),
            WorkerCall::Commit(kind, LaunchEffectState::Prepared),
            WorkerCall::Commit(kind, LaunchEffectState::Executing),
            WorkerCall::Apply(kind),
            WorkerCall::ReadLaunch(pending.id, pending.owner),
        ];
        let durable = harness.launch();
        if changed_public_id {
            assert!(
                matches!(result, Err(crate::LaunchWorkerError::Store(LaunchStoreError::Conflict { expected, actual }))
                if expected == pending.revision + 3 && actual == expected + 1)
            );
            assert_eq!(
                durable.work.effect.unwrap().state,
                LaunchEffectState::Executing
            );
            assert_eq!(durable.resolution.agent, ResolvedResource::Pending);
        } else {
            assert!(result.unwrap());
            expected_calls.extend([
                WorkerCall::Commit(kind, LaunchEffectState::Applied),
                WorkerCall::ReadAgent(agent_id.clone()),
            ]);
            assert!(durable.work.effect.is_none());
            assert_eq!(
                durable.resolution.agent,
                ResolvedResource::Created(agent_id)
            );
        }
        assert_eq!(*calls.lock().unwrap(), expected_calls);
        assert_eq!(durable.input_binding_sha256, Some("d".repeat(64)));
        assert_eq!(durable.first_message_command, Some(command));
    }
}

#[tokio::test]
async fn catalogue_profile_refusal_checks_erasure_before_settling() {
    for (code, erased, settled) in [
        ("frozen_profile_missing", true, "trigger_retired"),
        ("frozen_profile_missing", false, "frozen_profile_missing"),
        ("profile_unavailable", true, "profile_unavailable"),
    ] {
        let mut harness = Harness::pending();
        let calls = harness.record_worker_calls();
        let launch = harness.launch();
        harness.driver.reject_profile_lookup_and_recheck_publisher(
            LaunchResourceError::terminal(code, "The frozen profile could not be read"),
            erased,
        );

        harness.run(1).await;

        let mut expected = vec![WorkerCall::RefuseFrozenProfiles(
            harness.inputs.revision.content.target.clone(),
        )];
        if code == "frozen_profile_missing" {
            expected.extend([
                WorkerCall::RereadTriggerRevision(launch.trigger_id, launch.revision_digest),
                WorkerCall::ReadPublisherErasure(launch.id),
            ]);
        }
        expected.push(WorkerCall::RecordFailure(settled.into()));
        assert_eq!(*calls.lock().unwrap(), expected);
        assert_eq!(harness.launch().failure.unwrap().code, settled);
        assert!(harness.driver.calls().is_empty());
    }
}

#[tokio::test]
async fn terminal_agent_refusal_checks_the_revision_before_reading_publisher_erasure() {
    let kind = LaunchEffectKind::CreateAgent;
    for (revision, erased, expected_terminal) in [
        (Ok(true), false, Some("agent_launch_rejected")),
        (Ok(false), true, Some("trigger_retired")),
        (
            Err(LaunchResourceError::retryable(
                "revision_read_unavailable",
                "Retry the frozen revision read",
            )),
            true,
            None,
        ),
        (
            Err(LaunchResourceError::terminal(
                "revision_invalid",
                "Invalid frozen revision",
            )),
            true,
            None,
        ),
    ] {
        let mut harness = Harness::pending();
        let calls = harness.record_worker_calls();
        for minute in 1..5 {
            harness.run(minute).await;
        }
        let launch = harness.launch();
        let sandbox = launch.resolution.sandbox.id().unwrap().clone();
        let reread_failed = revision.is_err();
        let retryable = revision.as_ref().is_err_and(|error| error.retryable);
        harness
            .driver
            .reject_agent_creation_and_recheck_publisher(revision, erased);
        calls.lock().unwrap().clear();

        let result = harness.worker.run_one(&harness.launch_id, time(5)).await;
        let mut expected = vec![
            WorkerCall::ReadSandbox(sandbox),
            WorkerCall::Commit(kind, LaunchEffectState::Prepared),
            WorkerCall::Commit(kind, LaunchEffectState::Executing),
            WorkerCall::Apply(kind),
            WorkerCall::RereadTriggerRevision(launch.trigger_id, launch.revision_digest),
        ];
        let stored = harness.launch();
        if !reread_failed {
            expected.push(WorkerCall::ReadPublisherErasure(launch.id));
        }
        if let Some(code) = expected_terminal {
            assert!(result.unwrap());
            expected.extend([
                WorkerCall::Commit(kind, LaunchEffectState::RecoveryRequired),
                WorkerCall::RecordFailure(code.into()),
            ]);
            assert_eq!(stored.state, LaunchState::FailedTerminal);
            assert_eq!(stored.failure.unwrap().code, code);
        } else if retryable {
            assert!(result.unwrap());
            expected.push(WorkerCall::Commit(
                kind,
                LaunchEffectState::RecoveryRequired,
            ));
            assert_eq!(stored.state, LaunchState::AgentPending);
            assert_eq!(stored.work.attempts, 1);
        } else {
            assert!(
                matches!(result, Err(crate::LaunchWorkerError::Corrupt(detail)) if detail == "frozen Trigger revision is not usable")
            );
            assert_eq!(
                stored.work.effect.unwrap().state,
                LaunchEffectState::Executing
            );
        }
        assert_eq!(*calls.lock().unwrap(), expected);
    }
}

fn release_checkpoint(harness: &Harness, sandbox_id: &SandboxId, minute: u64) {
    harness.driver.mutate_sandbox(sandbox_id, |sandbox| {
        sandbox
            .claim_checkpoint_capture("capture".into(), stamp(minute), stamp(minute + 1))
            .unwrap();
        let fence = sandbox
            .lifecycle
            .checkpoint_capture
            .as_ref()
            .unwrap()
            .work
            .lease
            .as_ref()
            .unwrap()
            .fence;
        sandbox
            .require_checkpoint_writer_resume("capture", fence, stamp(minute))
            .unwrap();
        sandbox
            .claim_checkpoint_capture("resume".into(), stamp(minute), stamp(minute + 1))
            .unwrap();
        let fence = sandbox
            .lifecycle
            .checkpoint_capture
            .as_ref()
            .unwrap()
            .work
            .lease
            .as_ref()
            .unwrap()
            .fence;
        sandbox
            .complete_checkpoint_writer_resume("resume", fence, stamp(minute))
            .unwrap();
    });
}

#[tokio::test]
async fn expired_executing_effect_replays_one_external_resource_after_restart() {
    let harness = Harness::pending();
    harness
        .driver
        .set_crash_once(LaunchEffectKind::CreateSandbox);
    let worker = Arc::clone(&harness.worker);
    let launch_id = harness.launch_id.clone();
    let crashed = tokio::spawn(async move { worker.run_one(&launch_id, time(1)).await }).await;
    assert!(crashed.unwrap_err().is_panic());

    let executing = harness.launch();
    assert_eq!(
        executing.work.effect.as_ref().unwrap().state,
        LaunchEffectState::Executing
    );
    assert_eq!(harness.driver.resource_counts(), (1, 0, 0));

    let recovered_claim = harness
        .store
        .claim_launch(&harness.launch_id, "recovery-inspector", stamp(2), stamp(3))
        .await
        .unwrap()
        .unwrap();
    let accepted = executing.work.effect.as_ref().unwrap();
    let recovered = recovered_claim.work.effect.as_ref().unwrap();
    assert_eq!(recovered.state, LaunchEffectState::RecoveryRequired);
    assert_eq!(recovered.intent_key, accepted.intent_key);
    assert_eq!(recovered.attempt, accepted.attempt);

    let restarted = test_worker(
        Arc::clone(&harness.store),
        Arc::clone(&harness.driver),
        "restarted-launch-worker",
    );
    assert!(restarted
        .run_one(&harness.launch_id, time(4))
        .await
        .unwrap());
    let settled = harness.launch();
    assert_eq!(settled.state, LaunchState::SandboxPending);
    assert!(settled.work.effect.is_none());
    assert!(matches!(
        settled.resolution.sandbox,
        ResolvedResource::Created(_)
    ));
    assert_eq!(harness.driver.resource_counts(), (1, 0, 0));
    let calls = harness.driver.calls();
    assert_eq!(calls.len(), 2);
    assert!(calls
        .iter()
        .all(|call| call.kind == LaunchEffectKind::CreateSandbox));
    assert_eq!(calls[0].result_id, calls[1].result_id);
    assert!(calls.iter().all(|call| call.subject == settled.owner));
}

#[tokio::test]
async fn erased_publisher_recovers_the_admitted_agent_before_provider_dispatch() {
    let kind = LaunchEffectKind::CreateAgent;
    for (publisher_deleted, admission_retained) in [(false, true), (true, true), (true, false)] {
        let mut harness = Harness::pending();
        let calls = harness.record_worker_calls();
        for minute in 1..5 {
            harness.run(minute).await;
        }
        harness.driver.set_crash_once(kind);
        let worker = Arc::clone(&harness.worker);
        let launch_id = harness.launch_id.clone();
        let crashed = tokio::spawn(async move { worker.run_one(&launch_id, time(5)).await }).await;
        assert!(crashed.unwrap_err().is_panic());
        let launch = harness.launch();
        let effect = launch.work.effect.as_ref().unwrap();
        assert_eq!(
            (effect.kind, effect.state),
            (kind, LaunchEffectState::Executing)
        );
        let agent_id = AgentId(format!("agt_{}", launch.id));
        let sandbox_id = launch.resolution.sandbox.id().unwrap().clone();
        let workspace_id = launch.resolution.workspace.id().unwrap().clone();
        let admission = WorkerCall::ReadAdmittedAgent(launch.id.clone());

        if publisher_deleted {
            let mut inputs = harness.inputs.clone();
            inputs.revision.erase_publisher();
            harness.driver.install_context(inputs);
            let agent = harness.driver.agent_value(&agent_id);
            // The first read supplies frozen pins. The second is the recovery read.
            harness.driver.set_admitted_agent_results([
                Some(agent.clone()),
                admission_retained.then_some(agent),
            ]);
        }
        calls.lock().unwrap().clear();
        harness.run(6).await;
        let observed = std::mem::take(&mut *calls.lock().unwrap());
        let settled = harness.launch();

        if !publisher_deleted {
            assert_eq!(
                observed,
                [
                    WorkerCall::ReadSandbox(sandbox_id),
                    WorkerCall::Apply(kind),
                    WorkerCall::Commit(kind, LaunchEffectState::Applied),
                    WorkerCall::ReadAgent(agent_id.clone()),
                ]
            );
        } else if admission_retained {
            assert_eq!(
                observed,
                [
                    WorkerCall::ReadAdmittedAgent(launch.id),
                    WorkerCall::ReadSandbox(sandbox_id),
                    WorkerCall::ReadWorkspace(workspace_id),
                    admission,
                    WorkerCall::Commit(kind, LaunchEffectState::Applied),
                    WorkerCall::ReadAgent(agent_id.clone()),
                ]
            );
        } else {
            assert_eq!(
                observed,
                [
                    WorkerCall::ReadAdmittedAgent(launch.id),
                    WorkerCall::ReadSandbox(sandbox_id),
                    WorkerCall::ReadWorkspace(workspace_id),
                    admission,
                    WorkerCall::Commit(kind, LaunchEffectState::RecoveryRequired),
                    WorkerCall::RecordFailure("trigger_retired".into()),
                ]
            );
            assert_eq!(settled.state, LaunchState::FailedTerminal);
            assert_eq!(settled.failure.unwrap().code, "trigger_retired");
            assert_eq!(settled.resolution.agent, ResolvedResource::Pending);
            continue;
        }
        assert!(settled.failure.is_none());
        assert_eq!(
            settled.resolution.agent,
            ResolvedResource::Created(agent_id)
        );
        assert!(settled.work.effect.is_none());
    }
}

#[tokio::test]
async fn reused_sandbox_revive_refuses_a_valid_receipt_for_a_foreign_sandbox() {
    let kind = LaunchEffectKind::ReviveSandbox;
    for foreign in [false, true] {
        let sandbox_id = SandboxId("sbx_original".into());
        let mut harness = Harness::new(
            LaunchAuthorityClass::Visitor,
            reused_resolution(sandbox_id.clone(), None, None),
            Vec::new(),
            false,
        );
        let calls = harness.record_worker_calls();
        harness.driver.put_sandbox(sandbox_resource(
            &harness.inputs.profiles,
            harness.launch().owner,
            sandbox_id.clone(),
            SandboxStatus::Paused,
            SandboxOrigin::Manual,
        ));
        if foreign {
            harness
                .driver
                .set_invalid_result(kind, "sbx_foreign_readback");
        }

        harness.run(1).await;

        let mut expected = vec![
            WorkerCall::ReadSandbox(sandbox_id.clone()),
            WorkerCall::Commit(kind, LaunchEffectState::Prepared),
            WorkerCall::Commit(kind, LaunchEffectState::Executing),
            WorkerCall::Apply(kind),
            WorkerCall::Commit(kind, LaunchEffectState::Applied),
        ];
        let stored = harness.launch();
        assert_eq!(
            stored.resolution.sandbox,
            ResolvedResource::Reused(sandbox_id)
        );
        if foreign {
            expected.extend([
                WorkerCall::Commit(kind, LaunchEffectState::Applied),
                WorkerCall::RecordFailure("sandbox_effect_mismatch".into()),
            ]);
            assert_eq!(stored.state, LaunchState::FailedTerminal);
            assert_eq!(stored.failure.unwrap().code, "sandbox_effect_mismatch");
        } else {
            assert_eq!(stored.state, LaunchState::SandboxPending);
            assert!(stored.work.effect.is_none());
        }
        assert_eq!(*calls.lock().unwrap(), expected);
    }
}

#[tokio::test]
async fn reused_paused_sandbox_reblocks_until_revive_becomes_active() {
    let sandbox_id = SandboxId("sbx_paused".into());
    let harness = Harness::new(
        LaunchAuthorityClass::Visitor,
        reused_resolution(sandbox_id.clone(), None, None),
        Vec::new(),
        false,
    );
    harness.driver.put_sandbox(sandbox_resource(
        &harness.inputs.profiles,
        harness.launch().owner,
        sandbox_id.clone(),
        SandboxStatus::Paused,
        SandboxOrigin::Manual,
    ));

    harness.run(1).await;
    assert_eq!(
        harness.driver.sandbox_value(&sandbox_id).status,
        SandboxStatus::Reviving
    );
    harness.run(2).await;
    let blocked = harness.launch();
    assert_eq!(
        blocked.blocked_reason,
        Some(LaunchBlockedReason::SandboxPausedReviving)
    );
    let blocked_revision = blocked.revision;

    harness.run(3).await;
    let reblocked = harness.launch();
    assert_eq!(
        reblocked.blocked_reason,
        Some(LaunchBlockedReason::SandboxPausedReviving)
    );
    assert!(reblocked.revision > blocked_revision);

    harness.driver.mutate_sandbox(&sandbox_id, |sandbox| {
        sandbox.status = SandboxStatus::Active;
    });
    harness.run(4).await;
    let resumed = harness.launch();
    assert_eq!(resumed.blocked_reason, None);
    assert_eq!(resumed.state, LaunchState::WorkspacePending);
    let calls = harness.driver.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].kind, LaunchEffectKind::ReviveSandbox);
    assert_eq!(calls[0].capabilities, vec![Capability::LaunchTriggers]);
    assert_eq!(calls[0].authority, None);
}

#[tokio::test]
async fn reviving_block_waits_for_the_original_sandbox_owner_before_resuming() {
    let sandbox_id = SandboxId("sbx_reviving_owner".into());
    let mut harness = Harness::new(
        LaunchAuthorityClass::Visitor,
        reused_resolution(sandbox_id.clone(), None, None),
        Vec::new(),
        false,
    );
    let calls = harness.record_worker_calls();
    let owner = harness.launch().owner;
    harness.driver.put_sandbox(sandbox_resource(
        &harness.inputs.profiles,
        owner.clone(),
        sandbox_id.clone(),
        SandboxStatus::Paused,
        SandboxOrigin::Manual,
    ));
    harness.run(1).await;
    harness.run(2).await;
    assert_eq!(
        harness.launch().blocked_reason,
        Some(LaunchBlockedReason::SandboxPausedReviving),
    );
    harness.driver.mutate_sandbox(&sandbox_id, |sandbox| {
        sandbox.status = SandboxStatus::Active;
        sandbox.owner = layer2_core::SubjectId::new("foreign-owner");
    });
    calls.lock().unwrap().clear();

    harness.run(3).await;

    assert_eq!(
        std::mem::take(&mut *calls.lock().unwrap()),
        [WorkerCall::ReadSandbox(sandbox_id.clone())],
    );
    assert_eq!(
        harness.launch().blocked_reason,
        Some(LaunchBlockedReason::SandboxPausedReviving),
    );
    harness
        .driver
        .mutate_sandbox(&sandbox_id, |sandbox| sandbox.owner = owner);
    harness.run(4).await;
    assert_eq!(
        *calls.lock().unwrap(),
        [
            WorkerCall::ReadSandbox(sandbox_id.clone()),
            WorkerCall::ReadSandbox(sandbox_id)
        ],
    );
    assert_eq!(harness.launch().blocked_reason, None);
    assert_eq!(harness.launch().state, LaunchState::WorkspacePending);
    assert_eq!(harness.driver.calls().len(), 1);
}

#[tokio::test]
async fn trigger_waits_for_pause_to_settle_before_reviving() {
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};

    for phase in [OpExecPhase::Executing, OpExecPhase::FencingRollback] {
        let sandbox_id = SandboxId("sbx_inflight_pause".into());
        let harness = Harness::new(
            LaunchAuthorityClass::Visitor,
            reused_resolution(sandbox_id.clone(), None, None),
            Vec::new(),
            false,
        );
        let mut sandbox = sandbox_resource(
            &harness.inputs.profiles,
            harness.launch().owner,
            sandbox_id.clone(),
            SandboxStatus::Active,
            SandboxOrigin::Manual,
        );
        let mut lease = ActiveOpLease::successor(
            sandbox.operation_lease(),
            "fixture-pause".into(),
            MajorOpKind::PauseSandbox,
            "fixture-worker".into(),
            i64::try_from(layer2_core::seconds_from_rfc3339(&stamp(0)).unwrap() * 1_000).unwrap(),
        )
        .unwrap();
        lease.phase = phase;
        sandbox.status = SandboxStatus::Pausing;
        sandbox.hydrate_operation_lease(Some(lease.clone()));
        assert_eq!(sandbox.in_flight_operation(), Some(&lease));
        assert_eq!(sandbox.can_cancel_pause(), phase == OpExecPhase::Executing);
        harness.driver.put_sandbox(sandbox.clone());
        harness.run(1).await;
        let waiting = harness.launch();
        assert_eq!(waiting.state, LaunchState::Resolving);
        assert_eq!(waiting.work.attempts, 0);
        assert!(waiting.work.effect.is_none());
        assert!(harness.driver.calls().is_empty());
        assert_eq!(harness.driver.sandbox_value(&sandbox_id), sandbox);
        harness.driver.mutate_sandbox(&sandbox_id, |sandbox| {
            sandbox.status = SandboxStatus::Paused;
            sandbox.lifecycle.suspended_runtime = sandbox.runtime.take().map(Box::new);
        });
        assert!(harness
            .driver
            .sandbox_value(&sandbox_id)
            .in_flight_operation()
            .is_none());
        harness.run(2).await;
        assert_eq!(harness.launch().state, LaunchState::SandboxPending);
        assert_eq!(
            harness.driver.sandbox_value(&sandbox_id).status,
            SandboxStatus::Reviving
        );
        let calls = harness.driver.calls();
        assert_eq!(calls.len(), 1);
        let revive = &calls[0];
        assert_eq!(revive.kind, LaunchEffectKind::ReviveSandbox);
        assert_eq!(revive.subject, sandbox.owner);
        assert_eq!(revive.result_id, sandbox_id.as_str());
        harness.driver.mutate_sandbox(&sandbox_id, |sandbox| {
            sandbox.status = SandboxStatus::Active;
        });
        harness.run(3).await;
        assert_eq!(harness.launch().state, LaunchState::WorkspacePending);
        assert_eq!(harness.driver.calls().len(), 1);
    }
}

#[tokio::test]
async fn sandbox_paused_after_resolution_settles_revive_before_polling_again() {
    let sandbox_id = SandboxId("sbx_paused_race".into());
    let harness = Harness::new(
        LaunchAuthorityClass::Visitor,
        reused_resolution(sandbox_id.clone(), None, None),
        Vec::new(),
        false,
    );
    harness.driver.put_sandbox(sandbox_resource(
        &harness.inputs.profiles,
        harness.launch().owner,
        sandbox_id.clone(),
        SandboxStatus::Active,
        SandboxOrigin::Manual,
    ));
    harness.run(1).await;
    harness.driver.mutate_sandbox(&sandbox_id, |sandbox| {
        sandbox.status = SandboxStatus::Paused;
        sandbox.runtime = None;
    });

    harness.run(2).await;
    let revived = harness.launch();
    assert_eq!(revived.state, LaunchState::SandboxPending);
    assert!(revived.work.effect.is_none());
    assert_eq!(
        harness.driver.sandbox_value(&sandbox_id).status,
        SandboxStatus::Reviving
    );

    harness.run(3).await;
    assert_eq!(
        harness.launch().blocked_reason,
        Some(LaunchBlockedReason::SandboxPausedReviving)
    );
    let calls = harness.driver.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].kind, LaunchEffectKind::ReviveSandbox);
}

#[tokio::test]
async fn waiting_sandbox_revival_refuses_a_foreign_receipt_before_settlement() {
    let sandbox_id = SandboxId("sbx_waiting_owner".into());
    let mut harness = Harness::new(
        LaunchAuthorityClass::Visitor,
        reused_resolution(sandbox_id.clone(), None, None),
        Vec::new(),
        false,
    );
    let calls = harness.record_worker_calls();
    harness.driver.put_sandbox(sandbox_resource(
        &harness.inputs.profiles,
        harness.launch().owner,
        sandbox_id.clone(),
        SandboxStatus::Active,
        SandboxOrigin::Manual,
    ));
    harness.run(1).await;
    assert_eq!(harness.launch().state, LaunchState::SandboxPending);
    harness.driver.mutate_sandbox(&sandbox_id, |sandbox| {
        sandbox.status = SandboxStatus::Paused;
        sandbox.runtime = None;
    });
    let kind = LaunchEffectKind::ReviveSandbox;
    harness
        .driver
        .set_invalid_result(kind, "sbx_foreign_receipt");
    calls.lock().unwrap().clear();

    harness.run(2).await;

    let refused = harness.launch();
    assert_eq!(refused.state, LaunchState::FailedTerminal);
    assert_eq!(refused.failure.unwrap().code, "sandbox_effect_mismatch");
    assert_eq!(
        refused.resolution.sandbox,
        ResolvedResource::Reused(sandbox_id.clone())
    );
    assert_eq!(
        *calls.lock().unwrap(),
        [
            WorkerCall::ReadSandbox(sandbox_id),
            WorkerCall::Commit(kind, LaunchEffectState::Prepared),
            WorkerCall::Commit(kind, LaunchEffectState::Executing),
            WorkerCall::Apply(kind),
            WorkerCall::Commit(kind, LaunchEffectState::Applied),
            WorkerCall::Commit(kind, LaunchEffectState::Applied),
            WorkerCall::RecordFailure("sandbox_effect_mismatch".into()),
        ],
    );
}

#[tokio::test]
async fn failed_reused_sandbox_and_workspace_are_replaced() {
    let old_sandbox = SandboxId("sbx_failed_reused".into());
    let sandbox_harness = Harness::new(
        LaunchAuthorityClass::Visitor,
        reused_resolution(old_sandbox.clone(), None, None),
        Vec::new(),
        false,
    );
    sandbox_harness.driver.put_sandbox(sandbox_resource(
        &sandbox_harness.inputs.profiles,
        sandbox_harness.launch().owner,
        old_sandbox.clone(),
        SandboxStatus::Failed,
        SandboxOrigin::Manual,
    ));
    sandbox_harness.run(1).await;
    sandbox_harness.run(2).await;
    let replaced_sandbox = sandbox_harness.launch();
    assert!(matches!(
        &replaced_sandbox.resolution.sandbox,
        ResolvedResource::Created(id) if id != &old_sandbox
    ));
    assert_eq!(
        sandbox_harness.driver.calls()[0].kind,
        LaunchEffectKind::CreateSandbox
    );

    let live_sandbox = SandboxId("sbx_workspace_parent".into());
    let failed_workspace = WorkspaceId("wks_failed_reused".into());
    let workspace_harness = Harness::new(
        LaunchAuthorityClass::Visitor,
        reused_resolution(live_sandbox.clone(), Some(failed_workspace.clone()), None),
        Vec::new(),
        false,
    );
    let owner = workspace_harness.launch().owner;
    workspace_harness.driver.put_sandbox(sandbox_resource(
        &workspace_harness.inputs.profiles,
        owner.clone(),
        live_sandbox.clone(),
        SandboxStatus::Active,
        SandboxOrigin::Manual,
    ));
    workspace_harness.driver.put_workspace(workspace_resource(
        &workspace_harness.inputs.profiles,
        owner,
        live_sandbox,
        failed_workspace.clone(),
        WorkspaceStatus::Failed,
        WorkspaceOrigin::Manual,
    ));
    for minute in 1..=4 {
        workspace_harness.run(minute).await;
    }
    let replaced_workspace = workspace_harness.launch();
    assert!(matches!(
        &replaced_workspace.resolution.workspace,
        ResolvedResource::Created(id) if id != &failed_workspace
    ));
    assert_eq!(
        workspace_harness.driver.calls()[0].kind,
        LaunchEffectKind::CreateWorkspace
    );
}

#[tokio::test]
async fn service_grant_failure_blocks_rechecks_and_repairs_the_same_sandbox() {
    let service = ServiceId::new("source-control");
    let harness = Harness::new(
        LaunchAuthorityClass::Visitor,
        LaunchResolution::pending(),
        vec![ServiceRequirement {
            service: service.clone(),
            state: ServiceRequirementState::Satisfied,
        }],
        false,
    );
    harness.run(1).await;
    let sandbox_id = harness.launch().resolution.sandbox.id().unwrap().clone();
    harness.driver.mutate_sandbox(&sandbox_id, |sandbox| {
        sandbox.status = SandboxStatus::Failed;
        sandbox.failure = Some(TypedFailure {
            class: "service_not_granted".into(),
            detail: service.to_string(),
        });
    });
    harness
        .driver
        .set_requirement(service.clone(), ServiceRequirementState::Missing);

    harness.run(2).await;
    assert_eq!(
        harness.launch().blocked_reason,
        Some(LaunchBlockedReason::ConnectionRequired {
            service: service.clone()
        })
    );
    harness.run(3).await;
    assert_eq!(
        harness.launch().blocked_reason,
        Some(LaunchBlockedReason::ConnectionRequired {
            service: service.clone()
        })
    );

    harness
        .driver
        .set_requirement(service, ServiceRequirementState::Satisfied);
    harness.run(4).await;
    let repaired = harness.launch();
    assert_eq!(repaired.blocked_reason, None);
    assert_eq!(repaired.state, LaunchState::SandboxPending);
    assert_eq!(
        harness.driver.sandbox_value(&sandbox_id).status,
        SandboxStatus::Active
    );
    harness.run(5).await;
    assert_eq!(harness.launch().state, LaunchState::WorkspacePending);
    assert_eq!(harness.driver.resource_counts(), (1, 0, 0));
    let calls = harness.driver.calls();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0].kind, LaunchEffectKind::CreateSandbox);
    assert_eq!(calls[1].kind, LaunchEffectKind::RepairSandboxServiceGrant);
    assert_eq!(calls[0].result_id, calls[1].result_id);
}

#[tokio::test]
async fn service_grant_repair_refuses_unlisted_and_crossed_service_evidence() {
    for listed in [false, true] {
        let selected = ServiceId::new("source-control");
        let other = ServiceId::new("foreign-service");
        let mut harness = Harness::new(
            LaunchAuthorityClass::Visitor,
            LaunchResolution::pending(),
            vec![ServiceRequirement {
                service: if listed {
                    selected.clone()
                } else {
                    other.clone()
                },
                state: ServiceRequirementState::Satisfied,
            }],
            false,
        );
        let calls = harness.record_worker_calls();
        harness.run(1).await;
        let before = harness.launch();
        let sandbox_id = before.resolution.sandbox.id().unwrap().clone();
        harness.driver.mutate_sandbox(&sandbox_id, |sandbox| {
            sandbox.status = SandboxStatus::Failed;
            sandbox.failure = Some(TypedFailure {
                class: "service_not_granted".into(),
                detail: selected.to_string(),
            });
        });
        harness
            .driver
            .set_next_requirements(vec![ServiceRequirement {
                service: other,
                state: ServiceRequirementState::Satisfied,
            }]);
        calls.lock().unwrap().clear();

        harness.run(2).await;

        let stored = harness.launch();
        let mut expected = vec![WorkerCall::ReadSandbox(sandbox_id)];
        if listed {
            expected.push(WorkerCall::ReadRequirements(
                before.owner,
                vec![selected.clone()],
            ));
            assert_eq!(
                stored.blocked_reason,
                Some(LaunchBlockedReason::ConnectionRequired { service: selected }),
            );
            assert_eq!(
                stored.requirements.services[0].state,
                ServiceRequirementState::Unknown
            );
        } else {
            expected.push(WorkerCall::RecordFailure(
                "sandbox_service_failure_invalid".into(),
            ));
            assert_eq!(stored.state, LaunchState::FailedTerminal);
            assert_eq!(
                stored.failure.unwrap().code,
                "sandbox_service_failure_invalid"
            );
        }
        assert_eq!(*calls.lock().unwrap(), expected);
        assert_eq!(harness.driver.calls().len(), 1);
        if listed {
            let service = stored.requirements.services[0].service.clone();
            let requirement = ServiceRequirement {
                service: service.clone(),
                state: ServiceRequirementState::Satisfied,
            };
            harness
                .driver
                .set_next_requirements(vec![requirement.clone(), requirement]);
            calls.lock().unwrap().clear();
            harness.run(3).await;
            assert_eq!(
                *calls.lock().unwrap(),
                [WorkerCall::ReadRequirements(
                    stored.owner,
                    vec![service.clone()]
                )],
            );
            assert_eq!(
                harness.launch().blocked_reason,
                Some(LaunchBlockedReason::ConnectionRequired { service }),
            );
            assert_eq!(harness.driver.calls().len(), 1);
        }
    }
}

#[tokio::test]
async fn orchestration_pause_reblocks_and_resumes_at_the_same_boundary() {
    let harness = Harness::pending();
    harness.driver.set_paused(true);
    harness.run(1).await;
    let blocked = harness.launch();
    assert_eq!(
        blocked.blocked_reason,
        Some(LaunchBlockedReason::OrchestrationPaused)
    );
    assert!(harness.driver.calls().is_empty());

    let revision = blocked.revision;
    harness.run(2).await;
    assert!(harness.launch().revision > revision);
    assert_eq!(
        harness.launch().blocked_reason,
        Some(LaunchBlockedReason::OrchestrationPaused)
    );

    harness.driver.set_paused(false);
    harness.run(3).await;
    let resumed = harness.launch();
    assert_eq!(resumed.blocked_reason, None);
    assert_eq!(resumed.state, LaunchState::SandboxPending);
    assert_eq!(harness.driver.calls().len(), 1);
}

#[tokio::test]
async fn refused_pause_read_keeps_existing_block_and_settles_unblocked_work() {
    for already_blocked in [false, true] {
        let mut harness = Harness::pending();
        let calls = harness.record_worker_calls();
        if already_blocked {
            harness.driver.set_paused(true);
            harness.run(1).await;
            harness.driver.set_paused(false);
            assert_eq!(
                harness.launch().blocked_reason,
                Some(LaunchBlockedReason::OrchestrationPaused)
            );
        }
        harness
            .driver
            .refuse_next_pause_read(LaunchResourceError::terminal(
                "pause_read_unavailable",
                "The orchestration pause state is unavailable",
            ));

        harness.run(2).await;

        let launch = harness.launch();
        if already_blocked {
            assert_eq!(
                launch.blocked_reason,
                Some(LaunchBlockedReason::OrchestrationPaused)
            );
            assert!(launch.failure.is_none());
            assert!(calls.lock().unwrap().is_empty());
        } else {
            assert_eq!(launch.state, LaunchState::FailedTerminal);
            assert_eq!(launch.failure.unwrap().code, "pause_read_unavailable");
            assert_eq!(
                *calls.lock().unwrap(),
                [WorkerCall::RecordFailure("pause_read_unavailable".into())]
            );
        }
        assert!(harness.driver.calls().is_empty());
    }
}

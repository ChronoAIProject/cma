use std::sync::Arc;

use crate::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use crate::sandbox::lifecycle_test_support::{checkpoint, retained_launch_home, sandbox, NOW};
use crate::sandbox::store::{
    SandboxEventStore, SandboxLifecycleCommand, SandboxLifecycleCommandDisposition,
    SandboxLifecycleCommandResult, SandboxLifecycleCommandStore, SandboxStore, SandboxStoreError,
};
use crate::sandbox::{SandboxEventKind, SandboxReviveCause, SandboxStatus};
use crate::SubjectId;

use super::InMemorySandboxStore;

#[tokio::test]
async fn concurrent_revive_during_pause_preserves_authority_and_fences_stale_publication() {
    for phase in [OpExecPhase::Executing, OpExecPhase::FencingRollback] {
        let store = Arc::new(InMemorySandboxStore::default());
        let mut value = stored_sandbox();
        let mut lease = operation(&value, MajorOpKind::PauseSandbox);
        value.begin_pause(NOW.into(), None, lease.clone()).unwrap();
        value.revision = 1;
        lease.phase = phase;
        value.hydrate_operation_lease(Some(lease.clone()));
        store.create_sandbox(value.clone()).await.unwrap();
        let mut tasks = Vec::new();
        for _ in 0..16 {
            let store = store.clone();
            let value = value.clone();
            tasks.push(tokio::spawn(async move {
                store
                    .schedule_sandbox_lifecycle(SandboxLifecycleCommand::revive(
                        value.id,
                        value.owner,
                        NOW.into(),
                        SandboxReviveCause::TriggerLaunch,
                    ))
                    .await
                    .unwrap()
            }));
        }
        let mut scheduled = 0;
        let mut already_scheduled = 0;
        for task in tasks {
            let SandboxLifecycleCommandResult::Accepted(outcome) = task.await.unwrap() else {
                panic!("pause cancellation was refused for phase {phase:?}");
            };
            match outcome.disposition {
                SandboxLifecycleCommandDisposition::Scheduled => scheduled += 1,
                SandboxLifecycleCommandDisposition::AlreadyScheduled => already_scheduled += 1,
                SandboxLifecycleCommandDisposition::AlreadySatisfied => {
                    panic!("pause was still in progress for phase {phase:?}")
                }
            }
        }
        let stored = store.get_sandbox(&value.id).await.unwrap().unwrap();
        let active = stored.in_flight_operation().unwrap();
        assert_eq!(active.op_id, lease.op_id);
        assert_eq!(active.op_fence, lease.op_fence);
        assert_eq!(active.phase, OpExecPhase::FencingRollback);
        let events = store.sandbox_events(&stored.id, 0, 10).await.unwrap();
        if phase == OpExecPhase::Executing {
            assert_eq!(scheduled, 1);
            assert_eq!(already_scheduled, 15);
            assert_eq!(stored.revision, value.revision + 1);
            assert_eq!(events.len(), 1);
            assert_eq!(
                events[0].kind,
                SandboxEventKind::PauseCancellationRequested {
                    op_id: lease.op_id.clone(),
                    op_fence: lease.op_fence,
                }
            );
        } else {
            assert_eq!(scheduled, 0);
            assert_eq!(already_scheduled, 16);
            assert_eq!(stored, value);
            assert!(events.is_empty());
        }
        let mut newer = stored.clone();
        newer.revision += 1;
        store
            .save_sandbox(stored.revision, newer.clone())
            .await
            .unwrap();
        let mut stale = stored.clone();
        stale.revision += 1;
        assert_eq!(
            store.save_sandbox(stored.revision, stale).await,
            Err(SandboxStoreError::Conflict)
        );
        assert_eq!(store.get_sandbox(&stored.id).await.unwrap(), Some(newer));
    }
}

#[tokio::test]
async fn teardown_admission_and_foreign_ownership_refuse_pause_cancellation() {
    let store = InMemorySandboxStore::default();
    let mut value = stored_sandbox();
    let lease = operation(&value, MajorOpKind::PauseSandbox);
    value.begin_pause(NOW.into(), None, lease).unwrap();
    value.lifecycle.suspended_runtime = value.runtime.take().map(Box::new);
    value.revision = 1;
    value.validate().unwrap();
    store.create_sandbox(value.clone()).await.unwrap();
    assert_eq!(
        store
            .schedule_sandbox_lifecycle(SandboxLifecycleCommand::revive(
                value.id.clone(),
                SubjectId("stranger".into()),
                NOW.into(),
                SandboxReviveCause::TriggerLaunch
            ))
            .await,
        Err(SandboxStoreError::NotFound)
    );
    assert_eq!(
        store
            .schedule_sandbox_lifecycle(SandboxLifecycleCommand::revive(
                value.id.clone(),
                value.owner.clone(),
                NOW.into(),
                SandboxReviveCause::TriggerLaunch
            ))
            .await
            .unwrap(),
        SandboxLifecycleCommandResult::NotEligible(value.clone())
    );
    assert_eq!(
        store.get_sandbox(&value.id).await.unwrap(),
        Some(value.clone())
    );
    assert!(store
        .sandbox_events(&value.id, 0, 10)
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn pause_binds_owner_status_revision_work_and_event_in_one_application() {
    let store = InMemorySandboxStore::default();
    let value = stored_sandbox();
    let expected_revision = value.revision;
    store.create_sandbox(value.clone()).await.unwrap();

    let result = store
        .schedule_sandbox_lifecycle(SandboxLifecycleCommand::pause(
            value.id.clone(),
            value.owner.clone(),
            NOW.into(),
            Some("Paused by policy.".into()),
        ))
        .await
        .unwrap();
    let SandboxLifecycleCommandResult::Accepted(outcome) = result else {
        panic!("eligible pause was refused");
    };
    assert_eq!(
        outcome.disposition,
        SandboxLifecycleCommandDisposition::Scheduled
    );
    assert_eq!(outcome.sandbox.status, SandboxStatus::Pausing);
    assert_eq!(outcome.sandbox.revision, expected_revision + 1);
    value
        .validate_operation_successor(
            outcome.sandbox.in_flight_operation().unwrap(),
            MajorOpKind::PauseSandbox,
        )
        .unwrap();
    assert_eq!(
        store.sandbox_events(&value.id, 0, 10).await.unwrap()[0].kind,
        SandboxEventKind::StatusChanged {
            from: SandboxStatus::Active,
            to: SandboxStatus::Pausing,
        }
    );
}

#[tokio::test]
async fn repeated_and_concurrent_pause_commands_mutate_exactly_once() {
    let store = Arc::new(InMemorySandboxStore::default());
    let value = stored_sandbox();
    store.create_sandbox(value.clone()).await.unwrap();

    let mut tasks = Vec::new();
    for _ in 0..16 {
        let store = store.clone();
        let value = value.clone();
        tasks.push(tokio::spawn(async move {
            store
                .schedule_sandbox_lifecycle(SandboxLifecycleCommand::pause(
                    value.id,
                    value.owner,
                    NOW.into(),
                    None,
                ))
                .await
                .unwrap()
        }));
    }
    let mut scheduled = 0;
    let mut replayed = 0;
    for task in tasks {
        let SandboxLifecycleCommandResult::Accepted(outcome) = task.await.unwrap() else {
            panic!("identical pause was refused");
        };
        match outcome.disposition {
            SandboxLifecycleCommandDisposition::Scheduled => scheduled += 1,
            SandboxLifecycleCommandDisposition::AlreadyScheduled => replayed += 1,
            SandboxLifecycleCommandDisposition::AlreadySatisfied => {
                panic!("worker did not complete the pause")
            }
        }
    }
    assert_eq!(scheduled, 1);
    assert_eq!(replayed, 15);
    let stored = store.get_sandbox(&value.id).await.unwrap().unwrap();
    assert_eq!(stored.revision, value.revision + 1);
    value
        .validate_operation_successor(
            stored.in_flight_operation().unwrap(),
            MajorOpKind::PauseSandbox,
        )
        .unwrap();
    assert_eq!(
        store.sandbox_events(&value.id, 0, 10).await.unwrap().len(),
        1
    );
}

#[tokio::test]
async fn pause_hides_foreign_ownership_and_never_overwrites_other_work() {
    let store = InMemorySandboxStore::default();
    let mut busy = stored_sandbox();
    let lease = operation(&busy, MajorOpKind::RetireSandbox);
    busy.begin_retirement(NOW.into(), lease).unwrap();
    busy.revision = 1;
    store.create_sandbox(busy.clone()).await.unwrap();

    let foreign = store
        .schedule_sandbox_lifecycle(SandboxLifecycleCommand::pause(
            busy.id.clone(),
            SubjectId("stranger".into()),
            NOW.into(),
            None,
        ))
        .await;
    assert_eq!(foreign, Err(SandboxStoreError::NotFound));

    let result = store
        .schedule_sandbox_lifecycle(SandboxLifecycleCommand::pause(
            busy.id.clone(),
            busy.owner.clone(),
            NOW.into(),
            None,
        ))
        .await
        .unwrap();
    assert_eq!(
        result,
        SandboxLifecycleCommandResult::NotEligible(busy.clone())
    );
    assert_eq!(store.get_sandbox(&busy.id).await.unwrap(), Some(busy));
    assert!(store
        .sandbox_events(&sandbox().id, 0, 10)
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn numbered_retirement_takes_precedence_over_pause() {
    for phase in [OpExecPhase::Executing, OpExecPhase::FencingRollback] {
        let store = InMemorySandboxStore::default();
        let mut value = stored_sandbox();
        let mut lease = operation(&value, MajorOpKind::RetireSandbox);
        value.begin_retirement(NOW.into(), lease.clone()).unwrap();
        value.revision = 1;
        lease.phase = phase;
        value.hydrate_operation_lease(Some(lease));
        store.create_sandbox(value.clone()).await.unwrap();
        let result = store
            .schedule_sandbox_lifecycle(SandboxLifecycleCommand::pause(
                value.id.clone(),
                value.owner.clone(),
                NOW.into(),
                None,
            ))
            .await
            .unwrap();
        assert_eq!(
            result,
            SandboxLifecycleCommandResult::NotEligible(value.clone())
        );
        assert_eq!(store.get_sandbox(&value.id).await.unwrap(), Some(value));
    }
}

#[tokio::test]
async fn revive_pins_checkpoint_and_replays_without_changing_its_cause() {
    let store = InMemorySandboxStore::default();
    let mut value = stored_sandbox();
    value.status = SandboxStatus::Paused;
    value.runtime = None;
    value.lifecycle.checkpoints.latest = Some(checkpoint(9, "2026-09-05T00:29:00Z"));
    store.create_sandbox(value.clone()).await.unwrap();

    let first = store
        .schedule_sandbox_lifecycle(SandboxLifecycleCommand::revive(
            value.id.clone(),
            value.owner.clone(),
            NOW.into(),
            SandboxReviveCause::AgentMessage,
        ))
        .await
        .unwrap();
    let SandboxLifecycleCommandResult::Accepted(first) = first else {
        panic!("eligible revive was refused");
    };
    assert_eq!(
        first.disposition,
        SandboxLifecycleCommandDisposition::Scheduled
    );
    value
        .validate_operation_successor(
            first.sandbox.in_flight_operation().unwrap(),
            MajorOpKind::ReviveSandbox,
        )
        .unwrap();
    assert_eq!(
        first.sandbox.lifecycle.checkpoints,
        value.lifecycle.checkpoints
    );

    let replay = store
        .schedule_sandbox_lifecycle(SandboxLifecycleCommand::revive(
            value.id.clone(),
            value.owner.clone(),
            "2026-09-05T00:31:00Z".into(),
            SandboxReviveCause::ExplicitRequest,
        ))
        .await
        .unwrap();
    let SandboxLifecycleCommandResult::Accepted(replay) = replay else {
        panic!("revive replay was refused");
    };
    assert_eq!(
        replay.disposition,
        SandboxLifecycleCommandDisposition::AlreadyScheduled
    );
    assert_eq!(replay.sandbox, first.sandbox);
    assert_eq!(
        store.sandbox_events(&value.id, 0, 10).await.unwrap().len(),
        1
    );
}

#[tokio::test]
async fn already_reached_goal_is_a_content_free_noop() {
    let pause_store = InMemorySandboxStore::default();
    let mut paused = stored_sandbox();
    paused.status = SandboxStatus::Paused;
    paused.runtime = None;
    paused.lifecycle.checkpoints.latest = Some(checkpoint(4, "2026-09-05T00:29:00Z"));
    pause_store.create_sandbox(paused.clone()).await.unwrap();
    let SandboxLifecycleCommandResult::Accepted(outcome) = pause_store
        .schedule_sandbox_lifecycle(SandboxLifecycleCommand::pause(
            paused.id.clone(),
            paused.owner.clone(),
            NOW.into(),
            None,
        ))
        .await
        .unwrap()
    else {
        panic!("paused sandbox did not replay pause");
    };
    assert_eq!(
        outcome.disposition,
        SandboxLifecycleCommandDisposition::AlreadySatisfied
    );

    let revive_store = InMemorySandboxStore::default();
    let active = stored_sandbox();
    revive_store.create_sandbox(active.clone()).await.unwrap();
    let SandboxLifecycleCommandResult::Accepted(outcome) = revive_store
        .schedule_sandbox_lifecycle(SandboxLifecycleCommand::revive(
            active.id.clone(),
            active.owner.clone(),
            NOW.into(),
            SandboxReviveCause::ExplicitRequest,
        ))
        .await
        .unwrap()
    else {
        panic!("active sandbox did not replay revive");
    };
    assert_eq!(
        outcome.disposition,
        SandboxLifecycleCommandDisposition::AlreadySatisfied
    );
}

#[tokio::test]
async fn model_rejections_return_the_exact_stored_aggregate() {
    let pause_store = InMemorySandboxStore::default();
    let mut active = stored_sandbox();
    active.revision = u64::MAX;
    pause_store
        .lock()
        .sandboxes
        .insert(active.id.clone(), active.clone());

    let pause = pause_store
        .schedule_sandbox_lifecycle(SandboxLifecycleCommand::pause(
            active.id.clone(),
            active.owner.clone(),
            NOW.into(),
            None,
        ))
        .await
        .unwrap();
    assert_eq!(
        pause,
        SandboxLifecycleCommandResult::NotEligible(active.clone())
    );
    assert_eq!(
        pause_store.get_sandbox(&active.id).await.unwrap(),
        Some(active)
    );

    let revive_store = InMemorySandboxStore::default();
    let mut paused = stored_sandbox();
    paused.id.0 = "sbx_overflowing_revive".into();
    paused.lifecycle.home = Some(Box::new(retained_launch_home(&paused.id)));
    paused.status = SandboxStatus::Paused;
    paused.runtime = None;
    paused.lifecycle.checkpoints.latest = Some(checkpoint(3, "2026-09-05T00:29:00Z"));
    paused.revision = u64::MAX;
    revive_store
        .lock()
        .sandboxes
        .insert(paused.id.clone(), paused.clone());

    let revive = revive_store
        .schedule_sandbox_lifecycle(SandboxLifecycleCommand::revive(
            paused.id.clone(),
            paused.owner.clone(),
            NOW.into(),
            SandboxReviveCause::ExplicitRequest,
        ))
        .await
        .unwrap();
    assert_eq!(
        revive,
        SandboxLifecycleCommandResult::NotEligible(paused.clone())
    );
    assert_eq!(
        revive_store.get_sandbox(&paused.id).await.unwrap(),
        Some(paused)
    );
}

fn operation(value: &crate::sandbox::Sandbox, kind: MajorOpKind) -> ActiveOpLease {
    ActiveOpLease::successor(
        value.operation_lease(),
        format!("{}-fixture", value.id),
        kind,
        "fixture-worker".into(),
        i64::try_from(crate::seconds_from_rfc3339(NOW).unwrap()).unwrap() * 1000,
    )
    .unwrap()
}

pub(super) fn stored_sandbox() -> crate::sandbox::Sandbox {
    let mut value = sandbox();
    value.lifecycle.home = Some(Box::new(retained_launch_home(&value.id)));
    value.lifecycle.runtime_generation_high_water = 1;
    let binding = value.runtime.as_mut().unwrap();
    binding.provision_generation = Some(1);
    binding.boot_id = Some("a".repeat(32));
    value.revision = 1;
    value
}

#[tokio::test]
async fn funding_pause_fence_cannot_mutate_a_newer_sandbox_revision() {
    let store = InMemorySandboxStore::default();
    let value = stored_sandbox();
    store.create_sandbox(value.clone()).await.unwrap();
    let mut changed = value.clone();
    changed.name = "newer authority".into();
    changed.revision += 1;
    store
        .save_sandbox(value.revision, changed.clone())
        .await
        .unwrap();
    let command = SandboxLifecycleCommand::pause_for_prepaid_funding(
        value.id.clone(),
        value.owner,
        NOW.into(),
        Some("funding unavailable".into()),
        value.revision,
    );
    assert_eq!(
        store.schedule_sandbox_lifecycle(command.clone()).await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(
        store.get_sandbox(&value.id).await.unwrap().unwrap(),
        changed
    );
    assert!(matches!(
        store
            .schedule_sandbox_lifecycle(command.at_revision(changed.revision))
            .await
            .unwrap(),
        SandboxLifecycleCommandResult::Accepted(_)
    ));
}

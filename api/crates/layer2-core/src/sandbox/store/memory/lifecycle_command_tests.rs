use std::sync::Arc;

use crate::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use crate::sandbox::lifecycle_test_support::{checkpoint, retained_launch_home, sandbox, NOW};
use crate::sandbox::store::{
    NumberedPauseClaim, SandboxEventStore, SandboxLifecycleCommand,
    SandboxLifecycleCommandDisposition, SandboxLifecycleCommandResult,
    SandboxLifecycleCommandStore, SandboxStore, SandboxStoreError, SandboxWorkerStore,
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
    value.runtime = None;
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

#[tokio::test]
async fn two_numbered_pause_claimants_keep_one_successor_and_the_original_deadline() {
    use std::sync::Barrier;

    for phase in [OpExecPhase::Executing, OpExecPhase::FencingRollback] {
        let store = InMemorySandboxStore::default();
        let mut original = stored_sandbox();
        let lease = ActiveOpLease::successor(
            original.operation_lease(),
            "pause-race".into(),
            MajorOpKind::PauseSandbox,
            "original".into(),
            1,
        )
        .unwrap();
        original
            .begin_pause(NOW.into(), None, lease.clone())
            .unwrap();
        original.lifecycle.op_lease.as_mut().unwrap().phase = phase;
        original.revision = 1;
        store.create_sandbox(original.clone()).await.unwrap();
        let older_lease = original.in_flight_operation().unwrap();
        let barrier = Barrier::new(2);
        let (a, b) = std::thread::scope(|scope| {
            let a = scope.spawn(|| {
                barrier.wait();
                store.claim_expired_pause(&original, "a").unwrap()
            });
            let b = scope.spawn(|| {
                barrier.wait();
                store.claim_expired_pause(&original, "b").unwrap()
            });
            (a.join().unwrap(), b.join().unwrap())
        });
        let successor = match (a, b) {
            (NumberedPauseClaim::Applied(winner), NumberedPauseClaim::StaleFence)
            | (NumberedPauseClaim::StaleFence, NumberedPauseClaim::Applied(winner)) => winner,
            other => panic!("expected one applied claim and one stale fence, got {other:?}"),
        };
        assert_eq!(successor.op_fence, older_lease.op_fence + 1);
        assert_eq!(
            successor.originating_fence(),
            older_lease.originating_fence()
        );
        assert_eq!(successor.op_id, older_lease.op_id);
        assert_eq!(successor.phase, phase);
        assert_eq!(successor.deadline_at_ms, older_lease.deadline_at_ms);
        assert!(successor.lease_until_ms > successor.deadline_at_ms);

        let mut expected = original.clone();
        expected.lifecycle.op_lease = Some(successor);
        assert_eq!(
            store.get_sandbox(&original.id).await.unwrap(),
            Some(expected)
        );
        assert!(store
            .sandbox_events(&original.id, 0, 10)
            .await
            .unwrap()
            .is_empty());
    }
}

#[tokio::test]
async fn numbered_pause_checks_the_whole_row_and_leaves_ordinary_work_separate() {
    let store = InMemorySandboxStore::default();
    let mut parent = stored_sandbox();
    let live = ActiveOpLease::successor(
        parent.operation_lease(),
        "live-pause".into(),
        MajorOpKind::PauseSandbox,
        "numbered-holder".into(),
        i64::MAX - 30_001,
    )
    .unwrap();
    parent.begin_pause(NOW.into(), None, live.clone()).unwrap();
    parent.revision = 1;
    store.create_sandbox(parent.clone()).await.unwrap();

    assert_eq!(
        store.claim_expired_pause(&parent, "replacement").unwrap(),
        NumberedPauseClaim::Superseded,
    );
    let mut expected = parent.clone();
    expected.revision += 1;
    assert_eq!(
        store.claim_expired_pause(&expected, "replacement").unwrap(),
        NumberedPauseClaim::Superseded,
    );
    assert_eq!(
        store.claim_expired_pause(&parent, "").unwrap_err(),
        SandboxStoreError::InvalidTransaction("expired operation claim has invalid custody"),
    );

    let ordinary = store
        .claim_sandbox_work(
            &parent.id,
            "ordinary-holder",
            NOW.into(),
            "2026-09-05T00:30:21Z".into(),
        )
        .await
        .unwrap()
        .expect("ordinary work is independent of the numbered lease");
    assert_eq!(ordinary.operation_lease(), Some(&live));
    assert_eq!(
        ordinary.work.lease.as_ref().unwrap().holder,
        "ordinary-holder"
    );
}

#[test]
fn expired_pause_claim_rejects_an_empty_member_before_reading_the_expected_lease() {
    let store = InMemorySandboxStore::default();
    let expected = stored_sandbox();
    assert_eq!(
        store.claim_expired_pause(&expected, ""),
        Err(SandboxStoreError::InvalidTransaction(
            "expired operation claim has invalid custody",
        )),
    );
    assert_eq!(
        store.claim_expired_pause(&expected, "receiver"),
        Err(SandboxStoreError::InvalidTransaction(
            "expected an in-flight Sandbox Pause",
        )),
    );
}

#[tokio::test]
async fn expired_pause_refuses_a_changed_same_fence_row_before_claiming() {
    let store = InMemorySandboxStore::default();
    let mut admitted = stored_sandbox();
    let lease = ActiveOpLease::successor(
        admitted.operation_lease(),
        "pause-row".into(),
        MajorOpKind::PauseSandbox,
        "incumbent".into(),
        1_000,
    )
    .unwrap();
    admitted
        .begin_pause(NOW.into(), None, lease.clone())
        .unwrap();
    assert_eq!(
        store.claim_expired_pause(&admitted, "receiver").unwrap(),
        NumberedPauseClaim::Superseded
    );
    admitted.revision = 1;
    store.create_sandbox(admitted.clone()).await.unwrap();

    let mut overwritten = admitted.clone();
    overwritten.revision += 1;
    store
        .save_sandbox(admitted.revision, overwritten.clone())
        .await
        .unwrap();
    assert_eq!(
        store.claim_expired_pause(&admitted, "receiver").unwrap(),
        NumberedPauseClaim::Superseded
    );

    let mut same_revision = overwritten.clone();
    same_revision.name.push_str("-changed");
    assert_eq!(same_revision.revision, overwritten.revision);
    assert_eq!(
        same_revision.operation_lease(),
        overwritten.operation_lease()
    );
    assert_eq!(
        store
            .claim_expired_pause(&same_revision, "receiver")
            .unwrap(),
        NumberedPauseClaim::Superseded
    );
    assert_eq!(
        store.get_sandbox(&admitted.id).await.unwrap(),
        Some(overwritten.clone())
    );

    admitted.lifecycle.op_lease.as_mut().unwrap().op_fence += 1;
    assert_eq!(
        store.claim_expired_pause(&admitted, "receiver").unwrap(),
        NumberedPauseClaim::StaleFence
    );
    assert_eq!(
        store.get_sandbox(&admitted.id).await.unwrap(),
        Some(overwritten.clone())
    );

    let NumberedPauseClaim::Applied(successor) = store
        .claim_expired_pause(&overwritten, "incumbent")
        .unwrap()
    else {
        panic!("the exact current row can reacquire its expired custody");
    };
    assert_eq!(successor.op_fence, 2);
    assert_eq!(successor.owner_member, "incumbent");
    assert_eq!(successor.originating_fence(), 1);
    assert_eq!(successor.deadline_at_ms, 31_000);
    overwritten.lifecycle.op_lease = Some(successor);
    assert_eq!(
        store.get_sandbox(&admitted.id).await.unwrap(),
        Some(overwritten)
    );
}

#[tokio::test]
async fn pause_admission_records_only_newly_parked_agents_with_their_write_fences() {
    use crate::sandbox::lifecycle_test_support::agent;
    use crate::sandbox::store::{AgentLogStore, AgentStore};
    use crate::sandbox::{AgentLogKind, AgentStatus, FirstMessageDelivery, FirstMessageRecord};

    let store = InMemorySandboxStore::default();
    let parent = stored_sandbox();
    store.create_sandbox(parent.clone()).await.unwrap();
    let mut working = agent("agt_working", "conversation-working", 0);
    working.revision = 1;
    working.status = AgentStatus::Working;
    working.conversation.active_turn = Some(7);
    let mut first = FirstMessageRecord::new("request", "first work", NOW).unwrap();
    first.fence_dispatch(7, 1, NOW.into()).unwrap();
    working.conversation.first_message = Some(first);
    working.hydrate_operation_fence(11);
    working.work.next_fence = 41;
    store.create_agent(working.clone()).await.unwrap();
    let mut ready = agent("agt_ready", "conversation-ready", 0);
    ready.revision = 1;
    store.create_agent(ready.clone()).await.unwrap();
    let mut paused = agent("agt_paused", "conversation-paused", 0);
    paused.revision = 1;
    paused.status = AgentStatus::Paused;
    store.create_agent(paused.clone()).await.unwrap();
    let mut starting = agent("agt_starting", "conversation-starting", 0);
    starting.revision = 1;
    starting.status = AgentStatus::Starting;
    store.create_agent(starting.clone()).await.unwrap();
    let mut outside = ready.clone();
    outside.sandbox_id = crate::ids::SandboxId("sbx_outside".into());
    let outside_key = crate::ids::AgentId("agt_outside_key".into());
    store
        .lock()
        .agents
        .insert(outside_key.clone(), outside.clone());

    let command = SandboxLifecycleCommand::pause(parent.id.clone(), parent.owner, NOW.into(), None);
    let SandboxLifecycleCommandResult::Accepted(outcome) = store
        .schedule_sandbox_lifecycle(command.clone())
        .await
        .unwrap()
    else {
        panic!("Pause was not admitted");
    };
    let lease = outcome.sandbox.in_flight_operation().unwrap();
    let parking = store.lock().pause_parking[&parent.id].clone();
    assert_eq!(parking.operation_id, lease.op_id);
    assert_eq!(parking.originating_fence, lease.originating_fence());
    assert_eq!(
        parking.agents,
        vec![(ready.id.clone(), 1), (working.id.clone(), 12)]
    );
    assert_eq!(store.get_agent(&starting.id).await.unwrap(), Some(starting));
    assert_eq!(store.get_agent(&paused.id).await.unwrap(), Some(paused));
    assert_eq!(store.lock().agents.get(&outside_key), Some(&outside));
    for (id, fence) in &parking.agents {
        let parked = store.get_agent(id).await.unwrap().unwrap();
        assert_eq!(parked.status, AgentStatus::Paused);
        assert_eq!(parked.operation_fence(), *fence);
        assert_eq!(parked.conversation.active_turn, None);
    }
    let log = store.agent_log(&working.id, 0, 10).await.unwrap();
    assert_eq!(
        store
            .get_agent(&working.id)
            .await
            .unwrap()
            .unwrap()
            .work
            .next_fence,
        42
    );
    assert_eq!(log.len(), 3);
    assert_eq!(log[0].seq, 1);
    assert_eq!(log[0].appended_at, NOW);
    assert_eq!(
        log[0].kind,
        AgentLogKind::TurnInterrupted { turn_sequence: 7 }
    );
    assert_eq!(log[1].seq, 2);
    assert_eq!(log[1].appended_at, NOW);
    assert_eq!(
        log[1].kind,
        AgentLogKind::FirstMessageChanged {
            state: FirstMessageDelivery::Failed,
            recovery_generation: 0,
        }
    );
    assert_eq!(log[2].seq, 3);
    assert_eq!(log[2].appended_at, NOW);
    assert_eq!(
        log[2].kind,
        AgentLogKind::StatusChanged {
            from: AgentStatus::Working,
            to: AgentStatus::Paused,
        }
    );
    let written = store.get_agent(&working.id).await.unwrap().unwrap();
    assert_eq!(written.conversation.last_seq, 3);
    assert_eq!(
        written.conversation.first_message.unwrap().state,
        FirstMessageDelivery::Failed
    );
    let before_retry = store.sandbox_events(&parent.id, 0, 10).await.unwrap();
    assert_eq!(before_retry.len(), 3);
    assert_eq!(
        before_retry[2].kind,
        SandboxEventKind::AgentStatusChanged {
            agent_id: working.id.clone(),
            from: AgentStatus::Working,
            to: AgentStatus::Paused,
        }
    );
    assert!(before_retry.iter().all(|event| event.appended_at == NOW));
    let SandboxLifecycleCommandResult::Accepted(retry) =
        store.schedule_sandbox_lifecycle(command).await.unwrap()
    else {
        panic!("Pause replay was not accepted");
    };
    assert_eq!(
        retry.disposition,
        SandboxLifecycleCommandDisposition::AlreadyScheduled
    );
    assert_eq!(store.lock().pause_parking[&parent.id], parking);
    assert_eq!(
        store.sandbox_events(&parent.id, 0, 10).await.unwrap(),
        before_retry
    );
}

#[tokio::test]
async fn pause_admission_refusal_leaves_parent_agents_and_both_event_streams_unchanged() {
    use crate::sandbox::lifecycle_test_support::agent;
    use crate::sandbox::store::{AgentLogStore, AgentStore, SandboxTransactionStore};

    let store = InMemorySandboxStore::default();
    let parent = stored_sandbox();
    store.create_sandbox(parent.clone()).await.unwrap();
    let mut first = agent("agt_a", "conversation-a", 0);
    first.revision = 1;
    store.create_agent(first.clone()).await.unwrap();
    let mut missing_log = agent("agt_y", "conversation-y", 1);
    missing_log.revision = 1;
    missing_log.hydrate_operation_fence(u64::MAX);
    store.create_agent(missing_log.clone()).await.unwrap();
    let mut foreign = agent("agt_z", "conversation-z", 0);
    foreign.revision = 1;
    foreign.owner = SubjectId("foreign-owner".into());
    store.create_agent(foreign.clone()).await.unwrap();

    let command =
        SandboxLifecycleCommand::pause(parent.id.clone(), parent.owner.clone(), NOW.into(), None);
    let corrupt_key = crate::ids::AgentId("agt_corrupt_key".into());
    store
        .lock()
        .agents
        .insert(corrupt_key.clone(), foreign.clone());
    assert_eq!(
        store.schedule_sandbox_lifecycle(command.clone()).await,
        Err(SandboxStoreError::Corrupt(
            "stored Agent key disagrees with its identity".into()
        ))
    );
    store.lock().agents.remove(&corrupt_key);
    assert_eq!(
        store
            .commit_sandbox_lifecycle_command(&parent, &command)
            .await,
        Err(SandboxStoreError::SequenceConflict)
    );
    assert_eq!(
        store.schedule_sandbox_lifecycle(command).await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(
        store.get_sandbox(&parent.id).await.unwrap(),
        Some(parent.clone())
    );
    assert_eq!(
        store.get_agent(&first.id).await.unwrap(),
        Some(first.clone())
    );
    assert_eq!(
        store.get_agent(&missing_log.id).await.unwrap(),
        Some(missing_log)
    );
    assert_eq!(store.get_agent(&foreign.id).await.unwrap(), Some(foreign));
    assert!(store.agent_log(&first.id, 0, 10).await.unwrap().is_empty());
    assert!(store
        .sandbox_events(&parent.id, 0, 10)
        .await
        .unwrap()
        .is_empty());
    assert!(store.lock().pause_parking.is_empty());
}

#[tokio::test]
async fn pause_rollback_marker_preserves_the_first_cause_and_rejects_stale_custody() {
    use cma_operation_runner::fenced_timeout::{Confirmed, RollbackCause};

    let store = InMemorySandboxStore::default();
    let parent = stored_sandbox();
    store.create_sandbox(parent.clone()).await.unwrap();
    store
        .schedule_sandbox_lifecycle(SandboxLifecycleCommand::pause(
            parent.id.clone(),
            parent.owner,
            NOW.into(),
            None,
        ))
        .await
        .unwrap();
    let executing = store.numbered_pause_context(&parent.id).unwrap();
    assert_eq!(executing.owner_epoch, 0);
    assert_eq!(executing.attempt, 0);
    assert_eq!(executing.lease.phase, OpExecPhase::Executing);
    assert_eq!(
        store.mark_pause_fencing_rollback(&executing, None).unwrap(),
        Confirmed::Superseded,
    );
    assert_eq!(
        store
            .mark_pause_fencing_rollback(&executing, Some(RollbackCause::Deadline))
            .unwrap(),
        Confirmed::Superseded,
    );
    assert_eq!(
        store.mark_pause_fencing_rollback(&executing, Some(RollbackCause::CreateCredentialExpiry)),
        Err(SandboxStoreError::Conflict),
    );
    let mut wrong_epoch = executing.clone();
    wrong_epoch.owner_epoch = 1;
    assert_eq!(
        store
            .mark_pause_fencing_rollback(&wrong_epoch, Some(RollbackCause::EffectRefused))
            .unwrap(),
        Confirmed::Superseded,
    );

    let before = store.get_sandbox(&parent.id).await.unwrap().unwrap();
    assert_eq!(
        store
            .mark_pause_fencing_rollback(&executing, Some(RollbackCause::EffectRefused))
            .unwrap(),
        Confirmed::Applied(RollbackCause::EffectRefused),
    );
    let mut marked = executing.clone();
    marked.lease.phase = OpExecPhase::FencingRollback;
    assert_eq!(
        store.numbered_pause_context(&parent.id),
        Some(marked.clone())
    );
    let mut expected = before;
    expected.lifecycle.op_lease = Some(marked.lease.clone());
    assert_eq!(store.get_sandbox(&parent.id).await.unwrap(), Some(expected));
    assert_eq!(
        store
            .mark_pause_fencing_rollback(&executing, Some(RollbackCause::Deadline))
            .unwrap(),
        Confirmed::Replayed(RollbackCause::EffectRefused),
    );
    assert_eq!(
        store
            .mark_pause_fencing_rollback(&executing, Some(RollbackCause::CreateCredentialExpiry))
            .unwrap(),
        Confirmed::Replayed(RollbackCause::EffectRefused),
    );

    let expired = {
        let mut state = store.lock();
        let sandbox = state.sandboxes.get_mut(&parent.id).unwrap();
        sandbox.lifecycle.op_lease.as_mut().unwrap().lease_until_ms = 1;
        sandbox.clone()
    };
    assert_eq!(
        store.mark_pause_fencing_rollback(&marked, None).unwrap(),
        Confirmed::Superseded
    );
    let NumberedPauseClaim::Applied(successor) =
        store.claim_expired_pause(&expired, "receiver").unwrap()
    else {
        panic!("expired rollback must admit a successor");
    };
    assert_eq!(
        store.mark_pause_fencing_rollback(&marked, None).unwrap(),
        Confirmed::StaleFence
    );
    let authority = store.lock().pause_authority.remove(&parent.id).unwrap();
    assert_eq!(
        store.mark_pause_fencing_rollback(&marked, None).unwrap(),
        Confirmed::StaleFence
    );
    let mut current_without_authority = marked.clone();
    current_without_authority.lease = successor.clone();
    assert_eq!(
        store
            .mark_pause_fencing_rollback(&current_without_authority, None)
            .unwrap(),
        Confirmed::Superseded
    );
    store
        .lock()
        .pause_authority
        .insert(parent.id.clone(), authority);
    marked.lease = successor;
    assert_eq!(
        store.numbered_pause_context(&parent.id),
        Some(marked.clone())
    );
    assert_eq!(
        store.mark_pause_fencing_rollback(&marked, None).unwrap(),
        Confirmed::Replayed(RollbackCause::EffectRefused),
    );
    assert_eq!(
        store.sandbox_events(&parent.id, 0, 10).await.unwrap().len(),
        1
    );
}

#[tokio::test]
async fn pause_authority_refuses_each_changed_locked_runtime_field() {
    use cma_operation_runner::fenced_timeout::{Confirmed, RollbackCause};

    let store = InMemorySandboxStore::default();
    let parent = stored_sandbox();
    store.create_sandbox(parent.clone()).await.unwrap();
    store
        .schedule_sandbox_lifecycle(SandboxLifecycleCommand::pause(
            parent.id.clone(),
            parent.owner.clone(),
            NOW.into(),
            None,
        ))
        .await
        .unwrap();
    let context = store.numbered_pause_context(&parent.id).unwrap();
    let admitted = store.get_sandbox(&parent.id).await.unwrap().unwrap();
    let events = store.sandbox_events(&parent.id, 0, 10).await.unwrap();

    let mut changed_runtime = admitted.clone();
    changed_runtime.runtime.as_mut().unwrap().runtime_id = "runtime-new".into();
    let mut changed_boot = admitted.clone();
    changed_boot.runtime.as_mut().unwrap().boot_id = Some("b".repeat(32));
    let mut changed_generation = admitted.clone();
    changed_generation
        .runtime
        .as_mut()
        .unwrap()
        .provision_generation = Some(2);
    let mut changed_home = admitted.clone();
    changed_home
        .lifecycle
        .home_recovery
        .as_mut()
        .unwrap()
        .home_identity = "replacement-home".into();

    for changed in [
        changed_runtime,
        changed_boot,
        changed_generation,
        changed_home,
    ] {
        {
            let mut state = store.lock();
            state.sandboxes.insert(parent.id.clone(), changed.clone());
        }
        assert_eq!(changed.operation_lease(), Some(&context.lease));
        assert_eq!(store.numbered_pause_context(&parent.id), None);
        assert_eq!(
            store
                .mark_pause_fencing_rollback(&context, Some(RollbackCause::EffectRefused))
                .unwrap(),
            Confirmed::Superseded
        );
        assert_eq!(store.get_sandbox(&parent.id).await.unwrap(), Some(changed));
        assert_eq!(
            store.sandbox_events(&parent.id, 0, 10).await.unwrap(),
            events
        );
    }
}

#[tokio::test]
async fn owner_cancellation_records_the_same_cause_for_the_numbered_pause_reader() {
    use cma_operation_runner::fenced_timeout::{Confirmed, RollbackCause};

    let store = InMemorySandboxStore::default();
    let parent = stored_sandbox();
    store.create_sandbox(parent.clone()).await.unwrap();
    store
        .schedule_sandbox_lifecycle(SandboxLifecycleCommand::pause(
            parent.id.clone(),
            parent.owner.clone(),
            NOW.into(),
            None,
        ))
        .await
        .unwrap();
    let before = store.numbered_pause_context(&parent.id).unwrap();
    let previous = store.get_sandbox(&parent.id).await.unwrap().unwrap();
    store
        .schedule_sandbox_lifecycle(SandboxLifecycleCommand::revive(
            parent.id.clone(),
            parent.owner,
            NOW.into(),
            SandboxReviveCause::TriggerLaunch,
        ))
        .await
        .unwrap();
    let marked = store.numbered_pause_context(&parent.id).unwrap();
    assert!(marked.lease.confirms_rollback_of(&before.lease));
    assert_eq!(
        store.mark_pause_fencing_rollback(&marked, None).unwrap(),
        Confirmed::Replayed(RollbackCause::EffectRefused),
    );
    let mut staged = store.lock().clone();
    staged.pause_authority.get_mut(&parent.id).unwrap().cause = None;
    let recovery_cancel = SandboxEventKind::RecoveryPauseCancelled {
        op_id: marked.lease.op_id.clone(),
        op_fence: marked.lease.op_fence,
    };
    assert_eq!(
        super::transactions::pause_parking::record_cancellation(
            &mut staged,
            &previous,
            &recovery_cancel
        ),
        Ok(())
    );
    assert_eq!(staged.pause_authority[&parent.id].cause, None);
    let owner_cancel = SandboxEventKind::PauseCancellationRequested {
        op_id: marked.lease.op_id.clone(),
        op_fence: marked.lease.op_fence,
    };
    assert_eq!(
        super::transactions::pause_parking::record_cancellation(
            &mut staged,
            &previous,
            &owner_cancel
        ),
        Ok(())
    );
    assert_eq!(
        staged.pause_authority[&parent.id].cause,
        Some(RollbackCause::EffectRefused)
    );

    let wrong_event = SandboxEventKind::PauseCancellationRequested {
        op_id: marked.lease.op_id.clone(),
        op_fence: marked.lease.op_fence + 1,
    };
    let existing_cause = staged.pause_authority[&parent.id].cause;
    assert_eq!(
        super::transactions::pause_parking::record_cancellation(
            &mut staged,
            &previous,
            &wrong_event
        ),
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(staged.pause_authority[&parent.id].cause, existing_cause);

    let unrelated_event = SandboxEventKind::StatusChanged {
        from: SandboxStatus::Pausing,
        to: SandboxStatus::Active,
    };
    assert_eq!(
        super::transactions::pause_parking::record_cancellation(
            &mut staged,
            &previous,
            &unrelated_event
        ),
        Ok(())
    );
    assert_eq!(staged.pause_authority[&parent.id].cause, existing_cause);
    staged.pause_authority.remove(&parent.id);
    assert_eq!(
        super::transactions::pause_parking::record_cancellation(
            &mut staged,
            &previous,
            &wrong_event
        ),
        Ok(())
    );
    assert!(!staged.pause_authority.contains_key(&parent.id));

    let events = store.sandbox_events(&parent.id, 0, 10).await.unwrap();
    assert_eq!(events.len(), 2);
    assert_eq!(events[1].appended_at, NOW);
    assert_eq!(
        events[1].kind,
        SandboxEventKind::PauseCancellationRequested {
            op_id: marked.lease.op_id,
            op_fence: marked.lease.op_fence,
        }
    );
}

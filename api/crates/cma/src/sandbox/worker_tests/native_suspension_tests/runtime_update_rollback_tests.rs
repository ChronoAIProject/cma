use super::*;
use crate::sandbox::worker::SandboxWorkerConfig;
use crate::sandbox::worker_tests::runtime_image;
use crate::store::ImageUpdateEffect;
use layer2_core::sandbox::SandboxEventKind;

pub(in super::super) async fn run_expired_anchor(record_anchor_permit: bool) {
    run_rollback_anchor(record_anchor_permit, false, false).await;
}

pub(in super::super) async fn run_displaced_park_reservation() {
    run_rollback_anchor(true, false, true).await;
}

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set and the layer4-runtime ownership test executable"]
async fn owner_epoch_image_update_rollback() {
    run_rollback_anchor(true, true, false).await;
}

async fn run_rollback_anchor(
    record_anchor_permit: bool,
    prove_replacement_authority: bool,
    displace_park_reservation: bool,
) {
    let (client, db, store) = database().await;
    let store = Arc::new(store);
    let (original, first) = store
        .seed_worker_image_update_fixture(TARGET, false, "fixture-member")
        .await;
    let (rotating, target) = store
        .read_image_update_target(&first)
        .await
        .unwrap()
        .unwrap();
    let agent = store
        .seed_parked_image_update_agent(&rotating, &first)
        .await;
    let custody = Arc::new(MongoSandboxStore::retained_revive_fixture_custody(&client, &db).await);
    store.seed_image_update_custody(&original, &custody).await;
    let adapter = Arc::new(UpdateRuntime::new(&original, &agent, false));
    let topology = adapter.topology();
    let worker = retained_worker(store.clone(), adapter.clone()).await;
    let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
    let effects = || {
        UpdateEffects(NativeImageUpdate::new(
            store.clone(),
            adapter.clone(),
            Arc::new(NoopFundingAdapter),
            harness.credentials.clone(),
            custody.clone(),
            "test".into(),
        ))
    };
    let events = store.sandbox_events(&original.id, 0, 200).await.unwrap();

    adapter.refuse_status.store(true, Ordering::SeqCst);
    assert_eq!(
        execute_fixture_update(&worker, &store, &first, &effects())
            .await
            .unwrap(),
        Outcome::AwaitingQuiescence
    );
    let shard = layer2_core::sandbox_shard_id(original.id.as_str());
    let fencing = store
        .read_admitted_sandbox_operation(&original.id, shard)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(fencing.lease.phase, OpExecPhase::FencingRollback);
    assert!(store
        .read_anchored_image_rollback(&fencing)
        .await
        .unwrap()
        .is_none());

    adapter.allow_fence.store(true, Ordering::SeqCst);
    if !record_anchor_permit {
        adapter.hold_resume_permit(
            fencing
                .keys()
                .supervisor_operation_key(ImageUpdateEffect::StartAnchor.key())
                .to_string(),
        );
    }
    adapter
        .hold_upgrade
        .store(record_anchor_permit, Ordering::SeqCst);
    assert_eq!(
        execute_fixture_update(&worker, &store, &fencing, &effects())
            .await
            .unwrap(),
        Outcome::AwaitingQuiescence
    );
    let leg = store
        .read_anchored_image_rollback(&fencing)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(leg.target_finality.suspended_generation, target.generation);
    if prove_replacement_authority {
        use crate::dependency_test_support::owner_epoch_contract::{
            assert_replacement_authorized, bind_admitted_replacement, owner, replacement,
        };

        let current = store
            .read_admitted_sandbox_operation(&original.id, shard)
            .await
            .unwrap()
            .unwrap();
        let incumbent = owner(
            &original,
            &first.lease.owner_member,
            first.owner_epoch,
            original.runtime.as_ref().unwrap(),
        );
        let target_owner = replacement(&incumbent, first.owner_epoch, target.generation);
        let mut anchor = replacement(&target_owner, current.owner_epoch, leg.generation);
        anchor.runtime.boot_id = "c".repeat(32);
        assert_eq!(current.lease.owner_member, first.lease.owner_member);
        assert!(anchor.runtime.generation > target_owner.runtime.generation);
        let anchor = bind_admitted_replacement(
            &store,
            &current,
            original.runtime.as_ref().unwrap(),
            &target_owner,
            anchor,
        )
        .await;
        client.database(&db).drop().await.unwrap();
        assert_replacement_authorized(target_owner, anchor);
        return;
    }
    let target_permit = leg.target_finality.closed_launch.as_ref().unwrap();
    let Confirmed::Replayed(anchor_permit) = store
        .image_update_launch_permit_for_rollback(&fencing, ImageUpdateEffect::StartAnchor)
        .await
        .unwrap()
    else {
        panic!("the rollback must read its anchor launch permit");
    };
    assert_eq!(anchor_permit.is_some(), record_anchor_permit);
    assert_eq!(adapter.mutations(), (2, 1, 0, 0));
    assert_eq!(adapter.closure().1, None);

    let expired = store.expire_image_update_anchor_fixture(&fencing).await;
    let successor = store.take_over_image_update_fixture(&fencing).await;
    let restarted_worker = SandboxWorker::new(
        harness.worker_dependencies(store.clone(), adapter.clone(), harness.credentials.clone()),
        SandboxWorkerConfig::new(
            &successor.lease.owner_member,
            "test",
            runtime_image(),
            harness.policy.clone(),
        ),
    );
    let restarted_effects = effects();
    assert_ne!(successor.lease.owner_member, first.lease.owner_member);
    assert_eq!(successor.lease.deadline_at_ms, first.lease.deadline_at_ms);
    assert_eq!(successor.keys(), first.keys());
    assert_eq!(
        store.sandbox_events(&original.id, 0, 200).await.unwrap(),
        events
    );
    let before = store.get_sandbox(&original.id).await.unwrap().unwrap();
    assert_eq!(before.status, SandboxStatus::Rotating);
    assert!(restarted_effects
        .0
        .prove_stopped_without_image_update_launch(&fencing)
        .await
        .unwrap()
        .is_none());
    let evidence = restarted_effects
        .0
        .prove_stopped_without_image_update_launch(&successor)
        .await
        .unwrap();
    if record_anchor_permit {
        assert!(evidence.is_none());
    } else {
        let evidence =
            evidence.expect("the exact retained target is stopped before anchor dispatch");
        assert_eq!(evidence.generation, target.generation);
        assert_eq!(evidence.image, TARGET);
        assert_eq!(evidence.home_identity, topology.home_identity);

        // The provider still reports the same stopped source, but the
        // admitted rollback changes while that observation is in flight.
        use mongodb::bson::{doc, Document};
        let rows = client.database(&db).collection::<Document>("sandboxes");
        let id = original.id.to_string();
        let changed_deadline = expired - 1;
        let changed_rows = rows.clone();
        let changed_id = id.clone();
        adapter.after_next_stopped_inspection(Box::pin(async move {
            let changed = changed_rows
                .update_one(
                    doc! {"_id": changed_id, "op_image_update_rollback.deadline_at_ms": expired},
                    doc! {"$set": {"op_image_update_rollback.deadline_at_ms": changed_deadline}},
                )
                .await
                .unwrap();
            assert_eq!(changed.modified_count, 1);
        }));
        assert!(restarted_effects
            .0
            .prove_stopped_without_image_update_launch(&successor)
            .await
            .unwrap()
            .is_none());
        let (current, _, current_rollback) = store
            .read_image_update_unlaunched_source(&successor)
            .await
            .unwrap()
            .expect("the changed admission is still readable");
        assert_eq!(current, before);
        assert_eq!(current_rollback.unwrap().deadline_at_ms, changed_deadline);
        let restored = rows
            .update_one(
                doc! {"_id": id, "op_image_update_rollback.deadline_at_ms": changed_deadline},
                doc! {"$set": {"op_image_update_rollback.deadline_at_ms": expired}},
            )
            .await
            .unwrap();
        assert_eq!(restored.modified_count, 1);
    }

    adapter.hold_target_absence.store(true, Ordering::SeqCst);
    assert!(restarted_effects
        .0
        .prove_stopped_without_image_update_launch(&successor)
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        execute_fixture_update(&restarted_worker, &store, &successor, &restarted_effects)
            .await
            .unwrap(),
        Outcome::AwaitingQuiescence
    );
    assert_eq!(
        store.get_sandbox(&original.id).await.unwrap().as_ref(),
        Some(&before)
    );
    assert_eq!(
        store.sandbox_events(&original.id, 0, 200).await.unwrap(),
        events
    );
    let mut expected_fences =
        std::collections::BTreeSet::from([target_permit.operation_id.clone()]);
    expected_fences.extend(
        anchor_permit
            .into_iter()
            .map(|permit| permit.transition.operation_id),
    );
    assert_eq!(adapter.closure(), (expected_fences.clone(), None));
    let persisted = store
        .read_anchored_image_rollback(&successor)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(persisted.generation, leg.generation);
    assert_eq!(persisted.deadline_at_ms, expired);
    assert_eq!(persisted.target_finality, leg.target_finality);

    adapter.hold_target_absence.store(false, Ordering::SeqCst);
    if displace_park_reservation {
        use mongodb::bson::{doc, Document};

        let rows = client.database(&db).collection::<Document>("sandboxes");
        let id = original.id.to_string();
        let changed_deadline = expired - 1;
        let change_rows = rows.clone();
        let change_id = id.clone();
        adapter.after_next_stopped_inspection(Box::pin(async move {
            let changed = change_rows
                .update_one(
                    doc! {"_id": change_id, "op_image_update_rollback.deadline_at_ms": expired},
                    doc! {"$set": {"op_image_update_rollback.deadline_at_ms": changed_deadline}},
                )
                .await
                .unwrap();
            assert_eq!(changed.modified_count, 1);
        }));

        assert_eq!(
            execute_fixture_update(&restarted_worker, &store, &successor, &restarted_effects)
                .await
                .unwrap(),
            Outcome::AwaitingQuiescence
        );
        assert_eq!(adapter.closure(), (expected_fences.clone(), None));
        assert_eq!(adapter.mutations(), (2, 1, 0, 0));
        assert_eq!(
            store.get_sandbox(&original.id).await.unwrap(),
            Some(before.clone())
        );
        assert_eq!(
            store.sandbox_events(&original.id, 0, 200).await.unwrap(),
            events
        );

        let changed = store
            .read_anchored_image_rollback(&successor)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(changed.deadline_at_ms, changed_deadline);
        assert_eq!(changed.target_finality, persisted.target_finality);
        assert_eq!(changed.generation, persisted.generation);
        let restored = rows
            .update_one(
                doc! {"_id": id, "op_image_update_rollback.deadline_at_ms": changed_deadline},
                doc! {"$set": {"op_image_update_rollback.deadline_at_ms": expired}},
            )
            .await
            .unwrap();
        assert_eq!(restored.modified_count, 1);
    }
    if record_anchor_permit {
        adapter.lose_park.store(true, Ordering::SeqCst);
        assert_eq!(
            execute_fixture_update(&restarted_worker, &store, &successor, &restarted_effects)
                .await
                .unwrap(),
            Outcome::AwaitingQuiescence
        );
        assert_eq!(store.get_sandbox(&original.id).await.unwrap(), Some(before));
        assert_eq!(
            store.sandbox_events(&original.id, 0, 200).await.unwrap(),
            events
        );
    }
    assert_eq!(
        execute_fixture_update(&restarted_worker, &store, &successor, &effects())
            .await
            .unwrap(),
        Outcome::RolledBack
    );
    let paused = store.get_sandbox(&original.id).await.unwrap().unwrap();
    assert_eq!(paused.status, SandboxStatus::Paused);
    assert!(paused.runtime.is_none());
    assert!(paused.in_flight_operation().is_none());
    assert_eq!(paused.lifecycle.home, original.lifecycle.home);
    let binding = paused.retained_runtime_binding().unwrap();
    assert_eq!(binding.runtime_id, target.original.runtime_id);
    assert_eq!(binding.runtime_version, target.original.runtime_version);
    assert_eq!(binding.provision_generation, Some(leg.generation));
    assert!(binding.boot_id.is_none());
    let settled = store
        .read_settled_image_update(&paused)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(settled.rollback_deadline_at_ms, Some(expired));
    assert_eq!(settled.target_deadline_at_ms, first.lease.deadline_at_ms);
    assert_eq!(settled.generation, leg.generation);
    assert_eq!(settled.write_fence, successor.lease.op_fence);
    assert_eq!(
        adapter.closure(),
        (
            expected_fences,
            Some(
                successor
                    .keys()
                    .supervisor_operation_key("update.park_original")
                    .to_string()
            )
        )
    );
    assert_eq!(adapter.mutations(), (2, 1, 0, 0));
    let after = store.sandbox_events(&original.id, 0, 200).await.unwrap();
    assert_eq!(&after[..events.len()], events.as_slice());
    assert_eq!(after.len(), events.len() + 1);
    assert!(matches!(
        &after.last().unwrap().kind,
        SandboxEventKind::StatusChanged {
            from: SandboxStatus::Rotating,
            to: SandboxStatus::Paused
        }
    ));
    assert_eq!(
        store.get_agent(&agent.id).await.unwrap(),
        Some(agent.clone())
    );

    adapter.refuse_status.store(false, Ordering::SeqCst);
    // The first batch reply is deliberately lost by this provider double.
    adapter.accept_next_batch_reply();
    verify_same_image_revive(
        &restarted_worker,
        &store,
        &custody,
        &paused,
        &agent,
        &target.original.runtime_version,
        &successor,
    )
    .await;
    assert_eq!(adapter.topology(), topology);
    client.database(&db).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable MongoDB and the layer4-runtime ownership test executable"]
async fn owner_epoch_confirmed_target_anchor_and_takeover() {
    use crate::dependency_test_support::owner_epoch_contract::{
        assert_receiver_sequence_authorized, owner, replacement,
    };
    use crate::sandbox::worker::fenced_timeout::{RollbackCause, TimeoutPersistence};
    use crate::store::receiver_incarnation::ReceiverIncarnationTarget;
    use layer3_adapter::owner_protocol::{SandboxOwnerRecord, SandboxOwnerWatermark};
    use layer3_adapter::RuntimeHandle;

    for bind_anchor in [true, false] {
        let (client, db, store) = database().await;
        let (sandbox, first) = store
            .seed_worker_image_update_fixture(TARGET, false, "fixture-member")
            .await;
        let (rotating, target) = store
            .read_image_update_target(&first)
            .await
            .unwrap()
            .unwrap();
        let source = sandbox.runtime.as_ref().unwrap();
        let predecessor = owner(
            &sandbox,
            &first.lease.owner_member,
            first.owner_epoch,
            source,
        );
        let target_runtime =
            replacement(&predecessor, first.owner_epoch, target.generation).runtime;
        let target_reservation = store
            .reserve_receiver_incarnation(
                &first,
                ReceiverIncarnationTarget {
                    revision: rotating.revision,
                    runtime_id: &source.runtime_id,
                    generation: target.generation,
                    home_identity: &target_runtime.home_identity,
                },
            )
            .await
            .unwrap();
        let handle = RuntimeHandle::new(&source.runtime_id);
        assert!(!store
            .bound_receiver_matches(&first, &handle, &target_runtime)
            .await
            .unwrap());
        let watermark = SandboxOwnerWatermark {
            receiver: target_runtime.clone(),
            record: SandboxOwnerRecord::Present {
                owner: predecessor.clone(),
                retired: false,
            },
        };
        let target_owner = store
            .bind_receiver_incarnation(
                &first,
                &target_reservation,
                handle.as_str(),
                &target_runtime,
                Some(&watermark),
            )
            .await
            .unwrap();
        assert_eq!(target_owner.epoch, predecessor.epoch + 1);
        assert_receiver_sequence_authorized(&[predecessor.clone(), target_owner.clone()]);
        let executing = store
            .refresh_incarnation_context(&first)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(executing.owner_epoch, target_owner.epoch);
        assert!(store
            .bound_receiver_matches(&executing, &handle, &target_runtime)
            .await
            .unwrap());

        let phases = store.sandbox_phases("rotating");
        assert!(matches!(
            phases
                .mark_fencing_rollback(&executing, Some(RollbackCause::EffectRefused))
                .await
                .unwrap(),
            Confirmed::Applied(RollbackCause::EffectRefused)
        ));
        let mut rollback = executing.clone();
        rollback.lease.phase = OpExecPhase::FencingRollback;
        let mut anchor_runtime =
            replacement(&target_owner, target_owner.epoch, target.generation + 1).runtime;
        anchor_runtime.boot_id = "c".repeat(32);
        let (rollback_parent, _) = store
            .read_image_update_target(&rollback)
            .await
            .unwrap()
            .unwrap();
        let anchor = ReceiverIncarnationTarget {
            revision: rollback_parent.revision,
            runtime_id: handle.as_str(),
            generation: anchor_runtime.generation,
            home_identity: &anchor_runtime.home_identity,
        };
        let anchor_reservation = store
            .reserve_receiver_incarnation(&rollback, anchor)
            .await
            .unwrap();
        assert!(!store
            .bound_receiver_matches(&rollback, &handle, &anchor_runtime)
            .await
            .unwrap());
        let mut sequence = vec![predecessor, target_owner.clone()];
        let expected_anchor_epoch = target_owner.epoch + 1;
        if bind_anchor {
            let watermark = SandboxOwnerWatermark {
                receiver: anchor_runtime.clone(),
                record: SandboxOwnerRecord::Present {
                    owner: target_owner,
                    retired: false,
                },
            };
            let anchor_owner = store
                .bind_receiver_incarnation(
                    &rollback,
                    &anchor_reservation,
                    handle.as_str(),
                    &anchor_runtime,
                    Some(&watermark),
                )
                .await
                .unwrap();
            assert_eq!(anchor_owner.epoch, expected_anchor_epoch);
            rollback = store
                .refresh_incarnation_context(&rollback)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(rollback.owner_epoch, expected_anchor_epoch);
            sequence.push(anchor_owner);
        }

        let successor = store.take_over_image_update_fixture(&rollback).await;
        assert_eq!(successor.lease.op_id, first.lease.op_id);
        assert!(successor.lease.op_fence > rollback.lease.op_fence);
        assert_ne!(successor.lease.owner_member, rollback.lease.owner_member);
        assert!(successor.owner_epoch > expected_anchor_epoch);
        assert!(!store
            .bound_receiver_matches(&successor, &handle, &anchor_runtime)
            .await
            .unwrap());
        let mut successor_runtime = anchor_runtime.clone();
        successor_runtime.boot_id = "d".repeat(32);
        let successor_reservation = store
            .reserve_receiver_incarnation(&successor, anchor)
            .await
            .unwrap();
        let watermark = SandboxOwnerWatermark {
            receiver: successor_runtime.clone(),
            record: SandboxOwnerRecord::Present {
                owner: sequence.last().unwrap().clone(),
                retired: false,
            },
        };
        let successor_owner = store
            .bind_receiver_incarnation(
                &successor,
                &successor_reservation,
                handle.as_str(),
                &successor_runtime,
                Some(&watermark),
            )
            .await
            .unwrap();
        assert!(successor_owner.epoch > expected_anchor_epoch);
        let bound = store
            .refresh_incarnation_context(&successor)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(bound.owner_epoch, successor_owner.epoch);
        assert!(store
            .bound_receiver_matches(&bound, &handle, &successor_runtime)
            .await
            .unwrap());
        sequence.push(successor_owner);
        assert_receiver_sequence_authorized(&sequence);
        client.database(&db).drop().await.unwrap();
    }
}

pub(in super::super) async fn run_target_suspend_permit_refresh() {
    let (client, db, store) = database().await;
    let store = Arc::new(store);
    let (original, first) = store
        .seed_worker_image_update_fixture(TARGET, false, "fixture-member")
        .await;
    let (rotating, target) = store
        .read_image_update_target(&first)
        .await
        .unwrap()
        .unwrap();
    let agent = store
        .seed_parked_image_update_agent(&rotating, &first)
        .await;
    let custody = Arc::new(MongoSandboxStore::retained_revive_fixture_custody(&client, &db).await);
    store.seed_image_update_custody(&original, &custody).await;
    let adapter = Arc::new(UpdateRuntime::new(&original, &agent, false));
    let worker = retained_worker(store.clone(), adapter.clone()).await;
    let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
    let effects = UpdateEffects(NativeImageUpdate::new(
        store.clone(),
        adapter.clone(),
        Arc::new(NoopFundingAdapter),
        harness.credentials.clone(),
        custody,
        "test".into(),
    ));

    adapter.refuse_status.store(true, Ordering::SeqCst);
    assert_eq!(
        execute_fixture_update(&worker, &store, &first, &effects)
            .await
            .unwrap(),
        Outcome::AwaitingQuiescence
    );
    let shard = layer2_core::sandbox_shard_id(original.id.as_str());
    let fencing = store
        .read_admitted_sandbox_operation(&original.id, shard)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(fencing.lease.phase, OpExecPhase::FencingRollback);

    adapter.allow_fence.store(true, Ordering::SeqCst);
    adapter.hold_upgrade.store(true, Ordering::SeqCst);
    adapter
        .advance_version_after_target_suspend_read
        .store(true, Ordering::SeqCst);
    assert!(matches!(
        execute_fixture_update(&worker, &store, &fencing, &effects).await,
        Err(ExecError::Store(SandboxStoreError::Unavailable(message)))
            if message == "retained image rollback requires exact provider finality"
    ));
    assert!(store
        .read_anchored_image_rollback(&fencing)
        .await
        .unwrap()
        .is_none());
    let effect = ImageUpdateEffect::SuspendTarget;
    let Confirmed::Replayed(Some(spent)) = store
        .image_update_permit(&fencing, effect, None)
        .await
        .unwrap()
    else {
        panic!("rollback must retain the admitted target suspend permit");
    };
    assert_eq!(spent.transition.resource_version, "1");

    let successor = store.take_over_image_update_fixture(&fencing).await;
    let restarted_worker = SandboxWorker::new(
        harness.worker_dependencies(store.clone(), adapter.clone(), harness.credentials.clone()),
        SandboxWorkerConfig::new(
            &successor.lease.owner_member,
            "test",
            runtime_image(),
            harness.policy.clone(),
        ),
    );
    let mut refreshed = spent.clone();
    refreshed.transition.resource_version = "2".into();
    assert_eq!(
        store
            .refresh_image_update_suspend_permit(&fencing, effect, &spent, &refreshed)
            .await
            .unwrap(),
        Confirmed::StaleFence
    );
    assert_eq!(
        execute_fixture_update(&restarted_worker, &store, &successor, &effects)
            .await
            .unwrap(),
        Outcome::AwaitingQuiescence
    );
    assert_eq!(
        *adapter.target_suspend_versions.lock().unwrap(),
        [
            ("1".to_owned(), "2".to_owned()),
            ("2".to_owned(), "2".to_owned())
        ]
    );
    assert_eq!(
        store
            .image_update_permit(&successor, effect, None)
            .await
            .unwrap(),
        Confirmed::Replayed(Some(refreshed.clone()))
    );
    let leg = store
        .read_anchored_image_rollback(&successor)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(leg.target_finality.suspended_generation, target.generation);

    let mut after_stop = refreshed.clone();
    after_stop.transition.resource_version = "3".into();
    assert_eq!(
        store
            .refresh_image_update_suspend_permit(&successor, effect, &refreshed, &after_stop)
            .await
            .unwrap(),
        Confirmed::Superseded
    );

    store.expire_image_update_anchor_fixture(&successor).await;
    assert_eq!(
        execute_fixture_update(&restarted_worker, &store, &successor, &effects)
            .await
            .unwrap(),
        Outcome::RolledBack
    );
    let paused = store.get_sandbox(&original.id).await.unwrap().unwrap();
    assert_eq!(paused.status, SandboxStatus::Paused);
    assert!(paused.in_flight_operation().is_none());
    assert_eq!(paused.lifecycle.home, original.lifecycle.home);
    assert_eq!(
        paused.retained_runtime_binding().unwrap().runtime_version,
        target.original.runtime_version
    );
    client.database(&db).drop().await.unwrap();
}

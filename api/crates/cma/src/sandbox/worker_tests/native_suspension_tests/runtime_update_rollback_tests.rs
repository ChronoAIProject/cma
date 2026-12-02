use super::*;
use crate::sandbox::worker::SandboxWorkerConfig;
use crate::sandbox::worker_tests::runtime_image;
use crate::store::ImageUpdateEffect;
use layer2_core::sandbox::SandboxEventKind;

pub(in super::super) async fn run_expired_anchor(record_anchor_permit: bool) {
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
        worker
            .execute_admitted(&store, &first, &effects())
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
        worker
            .execute_admitted(&store, &fencing, &effects())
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
    }

    adapter.hold_target_absence.store(true, Ordering::SeqCst);
    assert!(restarted_effects
        .0
        .prove_stopped_without_image_update_launch(&successor)
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        restarted_worker
            .execute_admitted(&store, &successor, &restarted_effects)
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
    if record_anchor_permit {
        adapter.lose_park.store(true, Ordering::SeqCst);
        assert_eq!(
            restarted_worker
                .execute_admitted(&store, &successor, &restarted_effects)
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
        restarted_worker
            .execute_admitted(&store, &successor, &effects())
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

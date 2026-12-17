use super::*;
use layer2_core::sandbox::store::WorktreeStore;
use nonexecuting_recovery_tests::fenced_native::FencedNativeFixture;

async fn active_fixture() -> (FencedNativeFixture, Sandbox, SystemTime, Arc<SandboxWorker>) {
    let f = FencedNativeFixture::new().await;
    let created = f.create_with_empty_bootstrap_roster().await;
    let active = f
        .drive(&created.id, SandboxStatus::Active, &runtime_image())
        .await;
    let adapter = f.adapter(&runtime_image());
    crate::sandbox::runtime_attachment::adopt_bound_runtime(adapter.as_ref(), &active, "test")
        .await
        .unwrap();
    let worker = f.worker(&runtime_image());
    (f, active, SystemTime::now(), worker)
}

async fn schedule_pause(f: &FencedNativeFixture, active: &Sandbox, now: SystemTime) {
    f.store
        .schedule_sandbox_lifecycle(SandboxLifecycleCommand::pause(
            active.id.clone(),
            active.owner.clone(),
            rfc3339_at(now),
            None,
        ))
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn owner_restart_after_two_native_pause_revives_preserves_stop_and_conversation() {
    Box::pin(owner_restart_after_pause_revive(false, 2)).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn owner_restart_after_rollback_and_native_revive_preserves_stop_and_conversation() {
    Box::pin(owner_restart_after_pause_revive(true, 2)).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn owner_restart_after_rollback_and_multiple_legacy_revives_preserves_conversation() {
    Box::pin(owner_restart_after_pause_revive(true, 3)).await;
}

async fn owner_restart_after_pause_revive(rollback: bool, rounds: usize) {
    use crate::sandbox::agent_process_proof::RestartObservation;
    use crate::store::{MongoOperationStore, MongoSandboxStore};
    use layer2_core::sandbox::store::{AgentControlStore, AgentControlTarget, AgentStopRequest};
    use layer2_core::sandbox::{AgentRestartControl, AgentRestartService, AgentStopReason};
    use layer2_core::{Authorization, Caller, Capability};

    let (database, store) = MongoSandboxStore::open_routed_retirement_fixture().await;
    MongoOperationStore::open_for_test(database.client(), database.name())
        .await
        .unwrap();
    let store = store
        .enable_agent_ownership("fixture-member".into())
        .await
        .unwrap();
    let mut fixture = FencedNativeFixture::with_store(database, store, Vec::new()).await;
    let image = runtime_image();
    let created = fixture.create_with_empty_bootstrap_roster().await;
    let original = fixture
        .drive(&created.id, SandboxStatus::Active, &image)
        .await;
    let ready = fixture.prepare_agent(&original, SystemTime::now(), 1).await;
    let peer = fixture.prepare_agent(&original, SystemTime::now(), 2).await;
    let (_, agent_worker) =
        super::binding_retirement_tests::binding_workers(&fixture, fixture.adapter(&image)).await;
    let store = &fixture.store;
    let stopping = store
        .schedule_agent_stop(AgentStopRequest {
            target: AgentControlTarget::from(&ready),
            reason: AgentStopReason::Owner,
            requested_at: layer2_core::now_rfc3339(),
        })
        .await
        .unwrap()
        .into_agent();
    assert!(ready.operation_lease().is_none());
    assert_eq!(
        stopping.operation_lease().unwrap().op_fence,
        ready.work.next_fence
    );
    assert_eq!(stopping.work.next_fence, ready.work.next_fence + 1);
    assert!(agent_worker
        .run_one(&ready.id, SystemTime::now())
        .await
        .unwrap());
    let mut stopped = store.get_agent(&ready.id).await.unwrap().unwrap();
    assert_eq!(stopped.status, AgentStatus::Stopped);
    let mut receipt = store
        .read_owner_stop_acknowledgement(&stopped)
        .await
        .unwrap()
        .unwrap()
        .stop;
    assert_eq!(
        original.runtime.as_ref().unwrap().boot_id.as_ref(),
        Some(&receipt.runtime.boot_id)
    );

    let agents = fixture
        .database()
        .collection::<mongodb::bson::Document>("agents");
    let selector = mongodb::bson::doc! {"_id": ready.id.as_str()};
    let service = AgentRestartService::new(
        store.clone(),
        Arc::new(RestartObservation {
            store: store.clone(),
        }),
    );
    let caller = Caller::new(
        ready.owner.clone(),
        Authorization::new([Capability::UseOwnSandboxes]),
    );
    let mut parent = original;
    let mut legacy_closure = None;
    for round in 0..rounds {
        if rollback && round == 1 {
            let old = agents.find_one(selector.clone()).await.unwrap().unwrap();
            legacy_closure = Some(
                old.get_document("owner_stop_revive_closure")
                    .unwrap()
                    .clone(),
            );
            service
                .restart(&caller, &ready.id, "restart-rolled-back")
                .await
                .unwrap();
            let now = mongodb::bson::DateTime::now().timestamp_millis();
            agents
                .update_one(
                    selector.clone(),
                    mongodb::bson::doc! {"$set": {"op_lease.deadline_at_ms": now + 1_000}},
                )
                .await
                .unwrap();
            assert!(agent_worker
                .run_one(&ready.id, SystemTime::now())
                .await
                .unwrap());
            stopped = store.get_agent(&ready.id).await.unwrap().unwrap();
            assert_eq!(stopped.status, AgentStatus::Stopped);
            let (finality, qualified) = store
                .read_restart_stop(&stopped, &parent)
                .await
                .unwrap()
                .unwrap();
            assert!(qualified.is_none());
            assert_ne!(finality.stop, receipt);
            receipt = finality.stop;
        }
        let paused = fixture.pause(&parent).await;
        store
            .schedule_sandbox_lifecycle(SandboxLifecycleCommand::revive(
                paused.id,
                paused.owner,
                layer2_core::now_rfc3339(),
                SandboxReviveCause::ExplicitRequest,
            ))
            .await
            .unwrap();
        let revived = fixture
            .drive(&parent.id, SandboxStatus::Active, &image)
            .await;
        assert_eq!(revived.lifecycle.home, parent.lifecycle.home);
        let newer = revived.runtime.as_ref().unwrap();
        let older = parent.runtime.as_ref().unwrap();
        assert!(newer.provision_generation > older.provision_generation);
        assert_ne!(newer.boot_id, older.boot_id);
        assert_eq!(store.get_agent(&ready.id).await.unwrap().unwrap(), stopped);
        let peer_after = store.get_agent(&peer.id).await.unwrap().unwrap();
        assert_eq!(peer_after.status, AgentStatus::Ready);
        assert_eq!(
            peer_after.conversation.conversation_id,
            peer.conversation.conversation_id
        );
        assert_eq!(
            store
                .read_restart_stop(&stopped, &revived)
                .await
                .unwrap()
                .unwrap()
                .0
                .stop,
            receipt,
        );
        parent = revived;
    }

    let row = agents.find_one(selector.clone()).await.unwrap().unwrap();
    let closure = row.get_document("owner_stop_revive_closure").unwrap();
    assert_eq!(
        closure.get_i64("stopped_revision").unwrap(),
        i64::try_from(stopped.revision).unwrap()
    );
    agents
        .update_one(
            selector.clone(),
            mongodb::bson::doc! {
                "$set": {"owner_stop_revive_closure.runtime.home_identity": "unrelated-home"},
            },
        )
        .await
        .unwrap();
    assert!(matches!(
        service
            .restart(&caller, &ready.id, "restart-with-wrong-home")
            .await,
        Err(layer2_core::sandbox::AgentServiceError::ControlConflict)
    ));
    if rounds > 2 {
        let mut foreign = legacy_closure.clone().unwrap();
        foreign
            .get_document_mut("runtime")
            .unwrap()
            .insert("boot_id", "unrelated-boot");
        agents
            .update_one(
                selector.clone(),
                mongodb::bson::doc! {
                    "$set": {"owner_stop_revive_closure": foreign}
                },
            )
            .await
            .unwrap();
        assert!(matches!(
            service
                .restart(&caller, &ready.id, "restart-with-wrong-legacy-boot")
                .await,
            Err(layer2_core::sandbox::AgentServiceError::ControlConflict)
        ));
    }
    agents
        .update_one(
            selector,
            mongodb::bson::doc! {
                // Older releases left the prior Stop's witness across rollback.
                "$set": {"owner_stop_revive_closure": legacy_closure.as_ref().unwrap_or(closure)},
            },
        )
        .await
        .unwrap();

    let calls = || {
        fixture
            .provider
            .backend
            .agent_receiver_calls()
            .iter()
            .filter(|call| *call == "agent-receiver:restart")
            .count()
    };
    let start_count = calls();
    let accepted = service
        .restart(&caller, &ready.id, "restart-after-revive")
        .await
        .unwrap();
    let restarting = store.get_agent(&ready.id).await.unwrap().unwrap();
    let restart_fence = restarting.operation_lease().unwrap().op_fence;
    assert!(restart_fence >= stopped.work.next_fence);
    assert_eq!(restarting.work.next_fence, restart_fence + 1);
    let source = accepted.source.as_ref().unwrap();
    let binding = parent.runtime.as_ref().unwrap();
    assert_eq!(source.stop, receipt);
    assert_eq!(
        Some(source.runtime().generation),
        binding.provision_generation
    );
    assert_eq!(Some(&source.runtime().boot_id), binding.boot_id.as_ref());
    assert!(agent_worker
        .run_one(&ready.id, SystemTime::now())
        .await
        .unwrap());
    let restarted = store.get_agent(&ready.id).await.unwrap().unwrap();
    assert_eq!(restarted.status, AgentStatus::Ready);
    assert_eq!(
        restarted.conversation.conversation_id,
        ready.conversation.conversation_id
    );
    assert_eq!(calls(), start_count + 1);
    assert_eq!(
        service
            .restart(&caller, &ready.id, "restart-after-revive")
            .await
            .unwrap(),
        accepted,
    );
    assert_eq!(calls(), start_count + 1);
    fixture.finish().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn native_lifecycle_sweep_chains_pause_and_resume_with_fresh_fences_and_same_home() {
    let (mut f, active, now, worker) = active_fixture().await;
    let first = f.prepare_agent(&active, now, 1).await;
    let second = f.prepare_agent(&active, now, 2).await;
    let mut topology = Vec::new();
    for agent in [&first, &second] {
        let workspace = f
            .store
            .get_workspace(&agent.workspace_id)
            .await
            .unwrap()
            .unwrap();
        let worktree = f
            .store
            .get_worktree(&agent.worktree_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(workspace.id, agent.workspace_id);
        assert_eq!(worktree.workspace_id, workspace.id);
        assert_eq!(worktree.agent_id.as_ref(), Some(&agent.id));
        topology.push((workspace, worktree));
    }
    let original = f.provider.backend.snapshot().await;
    schedule_pause(&f, &active, now).await;
    let admitted = f.stored(&active.id).await;
    assert_eq!(worker.run_due(SystemTime::now()).await.unwrap(), 1);
    let paused = f.stored(&active.id).await;
    assert_eq!(paused.status, SandboxStatus::Paused);
    let pause_lease = admitted.in_flight_operation().unwrap();
    assert_eq!(pause_lease.op_kind, MajorOpKind::PauseSandbox);
    assert_eq!(
        paused.operation_lease().unwrap().op_fence,
        pause_lease.op_fence
    );
    assert!(paused.in_flight_operation().is_none());
    assert!(paused.work.lease.is_none());
    assert_eq!(paused.lifecycle.home, active.lifecycle.home);
    assert_eq!(
        paused.lifecycle.suspended_runtime.as_deref(),
        active.runtime.as_ref()
    );
    f.store
        .schedule_sandbox_lifecycle(SandboxLifecycleCommand::revive(
            paused.id.clone(),
            paused.owner.clone(),
            rfc3339_at(now),
            SandboxReviveCause::ExplicitRequest,
        ))
        .await
        .unwrap();
    let revive = f.stored(&active.id).await;
    let revive_lease = revive.in_flight_operation().unwrap();
    assert_eq!(revive_lease.op_kind, MajorOpKind::ReviveSandbox);
    assert!(revive_lease.op_fence > pause_lease.op_fence);
    assert_ne!(revive_lease.op_id, pause_lease.op_id);
    assert_eq!(worker.run_due(SystemTime::now()).await.unwrap(), 1);
    let resumed = f.stored(&active.id).await;
    assert_eq!(
        resumed.status,
        SandboxStatus::Active,
        "{:?}",
        resumed.failure
    );
    assert_eq!(
        resumed.operation_lease().unwrap().op_fence,
        revive_lease.op_fence
    );
    assert!(resumed.in_flight_operation().is_none());
    assert!(resumed.work.lease.is_none());
    assert_eq!(resumed.lifecycle.home, active.lifecycle.home);
    assert_eq!(
        resumed.runtime.as_ref().unwrap().runtime_id,
        active.runtime.as_ref().unwrap().runtime_id
    );
    let restored = f.provider.backend.snapshot().await;
    assert_eq!(restored.workspaces, original.workspaces);
    assert_eq!(restored.worktrees, original.worktrees);
    assert_eq!(restored.homes, original.homes);
    for previous in [first, second] {
        let after = f.store.get_agent(&previous.id).await.unwrap().unwrap();
        assert_eq!(after.status, AgentStatus::Ready);
        assert_eq!(
            after.conversation.conversation_id,
            previous.conversation.conversation_id
        );
        assert!(after.conversation.runtime_generation > previous.conversation.runtime_generation);
    }
    for (workspace, worktree) in topology {
        assert_eq!(
            f.store.get_workspace(&workspace.id).await.unwrap(),
            Some(workspace)
        );
        assert_eq!(
            f.store.get_worktree(&worktree.id).await.unwrap(),
            Some(worktree)
        );
    }
    let events = f.store.sandbox_events(&active.id, 0, 200).await.unwrap();
    assert!(events.windows(2).all(|pair| pair[1].seq == pair[0].seq + 1));
    assert_eq!(worker.run_due(SystemTime::now()).await.unwrap(), 0);
    f.finish().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn native_lifecycle_sweep_yields_after_retry_without_replaying_effects_before_due() {
    let (f, active, now, worker) = active_fixture().await;
    schedule_pause(&f, &active, now).await;
    f.provider
        .backend
        .lose_suspend
        .store(true, Ordering::SeqCst);
    assert_eq!(worker.run_due(SystemTime::now()).await.unwrap(), 1);
    let retry = f.stored(&active.id).await;
    assert_eq!(retry.status, SandboxStatus::Pausing);
    let (attempt, due) = f.retry_state(&active.id).await;
    assert_eq!(attempt, 1);
    let due = due.unwrap();
    assert!(due > now);
    assert!(retry.work.lease.is_none());
    let calls = f.provider.backend.calls.snapshot();
    assert_eq!(worker.run_due(now).await.unwrap(), 0);
    assert_eq!(f.stored(&active.id).await, retry);
    assert_eq!(f.provider.backend.calls.snapshot(), calls);
    if let Ok(wait) = due.duration_since(SystemTime::now()) {
        tokio::time::sleep(wait + Duration::from_millis(5)).await;
    }
    assert_eq!(worker.run_due(SystemTime::now()).await.unwrap(), 1);
    assert_eq!(f.stored(&active.id).await.status, SandboxStatus::Paused);
    assert_eq!(
        f.provider
            .backend
            .calls
            .snapshot()
            .iter()
            .filter(|s| s.as_str() == "suspend")
            .count(),
        1
    );
    f.finish().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn native_retirement_sweep_chains_steps_and_stops_before_purge_wait() {
    let (f, active, now, worker) = active_fixture().await;
    schedule_pause(&f, &active, now).await;
    worker.run_due(SystemTime::now()).await.unwrap();
    let paused = f.stored(&active.id).await;
    use crate::sandbox::native_retire::{RetireRequest, RetirementOutcome};
    assert_eq!(paused.status, SandboxStatus::Paused);
    let seal_at = mongodb::bson::DateTime::now().timestamp_millis();
    let RetirementOutcome::Sealed(receipt) = f
        .store
        .seal_retirement(&RetireRequest {
            sandbox_id: &paused.id,
            owner: &paused.owner,
            op_id: "fixture-retirement-sweep",
            member: "fixture-member",
            now_ms: seal_at,
        })
        .await
        .unwrap()
    else {
        panic!("numbered Retire must seal once");
    };
    let pending = f.stored(&paused.id).await;
    assert_eq!(pending.status, SandboxStatus::Retiring);
    assert_eq!(
        pending.in_flight_operation().unwrap().op_fence,
        receipt.op_fence
    );
    assert!(pending.purge_after.is_none());
    worker.install_sealed_retirements(f.store.clone()).unwrap();
    assert_eq!(worker.run_due(SystemTime::now()).await.unwrap(), 0);
    settle_native_retirement_home(&f, &paused).await;
    assert_eq!(worker.run_due(SystemTime::now()).await.unwrap(), 1);
    let retired = f.stored(&active.id).await;
    assert_eq!(
        retired.status,
        SandboxStatus::Retired,
        "{:?}",
        retired.failure
    );
    assert!(retired.lifecycle.home.as_ref().unwrap().released);
    assert!(retired.lifecycle.suspended_runtime.is_none());
    assert!(retired.in_flight_operation().is_none());
    assert!(stamp_time(retired.purge_after.as_deref().unwrap()) > now);
    assert_eq!(worker.run_due(now).await.unwrap(), 0);
    f.finish().await;
}

async fn settle_native_retirement_home(fixture: &FencedNativeFixture, paused: &Sandbox) {
    use crate::outbox::authority::StoredHomeAuthority;
    use crate::outbox::home::{tests::settle_claimed_home, HomeRelease};
    use crate::store::outbox_debts::{ClaimOutcome, DebtPayload, WriteDisposition};
    use layer2_core::{sandbox_shard_id, OutboxStatus};
    use layer3_adapter::agent_sandbox::NativePoolControl;
    use layer3_adapter::HomeVolumeStore;

    let adapter = fixture.adapter(&runtime_image());
    let source = paused.retained_runtime_binding().unwrap();
    let request =
        crate::sandbox::runtime_attachment::retained_runtime_request(paused, source, "test")
            .unwrap();
    // Pause already proved compute absent. Keep the exact retained Home and
    // provider Claim available until the real Outbox effect releases them.
    adapter.verify_suspended_runtime(&request).await.unwrap();
    let pools = fixture.provider.backend.pools.as_ref().unwrap();
    let claims = pools.inventory_claims().await.unwrap();
    let [original] = claims.as_slice() else {
        panic!("one original native Claim is required");
    };
    let attachment = paused
        .lifecycle
        .home
        .as_ref()
        .unwrap()
        .attachment()
        .unwrap();
    assert_eq!(original.request.home, attachment.request);
    assert_eq!(
        HomeVolumeStore::inventory(pools.as_ref()).await.unwrap(),
        vec![attachment]
    );

    let writer = fixture.store.outbox_debts();
    let now = mongodb::bson::DateTime::now().timestamp_millis();
    let debts = writer
        .due_in(&[sandbox_shard_id(paused.id.as_str())], now, 10)
        .await
        .unwrap();
    let [debt] = debts.as_slice() else {
        panic!("one original Home debt is required");
    };
    let DebtPayload::Home(target) = &debt.payload else {
        panic!("expected confirmed original Home debt");
    };
    assert_eq!(target.home.sandbox_id, paused.id.as_str());
    let ClaimOutcome::Claimed(claim) = writer
        .claim_in(debt, "fixture-retirement-worker", now, now + 60_000)
        .await
        .unwrap()
    else {
        panic!("expected numbered Home debt claim");
    };
    pools.require_home_debt_checkpoint(
        fixture
            .database()
            .collection(cma_service_migrations::atomic_lifecycle::OUTBOX_DEBTS),
        debt.debt_key.clone(),
        fixture.provider.harness.backend.clone(),
        None,
    );
    let release = HomeRelease::new(adapter, Arc::new(StoredHomeAuthority::new(writer.clone())));
    let result = settle_claimed_home(&release, debt, &claim, &|| true)
        .await
        .unwrap();
    assert!(pools.inventory_claims().await.unwrap().is_empty());
    assert!(HomeVolumeStore::inventory(pools.as_ref())
        .await
        .unwrap()
        .is_empty());
    assert_eq!(
        writer
            .finish_claim(
                &claim,
                result,
                mongodb::bson::DateTime::now().timestamp_millis()
            )
            .await
            .unwrap(),
        WriteDisposition::Applied(OutboxStatus::Settled)
    );
}

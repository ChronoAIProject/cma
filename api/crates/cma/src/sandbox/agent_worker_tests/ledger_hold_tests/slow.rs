use super::*;
use crate::agent_manager::shard_router::DispatchRouting;
use crate::store::MongoSandboxStore;
use mongodb::bson::DateTime;

fn hold() -> AdapterError {
    AdapterError::RuntimeLedgerHold("synthetic ledger hold".into())
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn ledger_hold_delay_starts_after_slow_failure_on_every_effect_path() {
    for (kind, effect) in [
        (MajorOpKind::StartAgent, ReceiverEffect::Open),
        (MajorOpKind::StopAgent, ReceiverEffect::Stop),
        (MajorOpKind::DeleteAgent, ReceiverEffect::Purge),
    ] {
        let (fixture, receiver) = scoped_receiver().await;
        let h = &fixture.harness;
        let (agent, admitted) = prepare_control(&fixture, "slow-ledger-hold", kind).await;
        let candidate = fixture.candidate(&agent.id).await;
        let delay = Duration::from_millis(1_200);
        receiver.refuse_after(effect, hold(), delay);
        let began = SystemTime::now();
        fixture.run(&candidate).await;
        let pending = h.stored(&agent.id).await;
        let lease = fixture.lease(&agent.id).await;
        let ready_at = DateTime::parse_rfc3339_str(&pending.work.ready_at)
            .unwrap()
            .to_system_time();
        assert_eq!(pending.status, agent.status);
        assert_eq!(pending.conversation, agent.conversation);
        assert_eq!(pending.work.attempts, 1);
        assert_eq!(lease.op_id, admitted.op_id);
        assert_eq!(lease.originating_fence(), admitted.originating_fence());
        assert_eq!(lease.deadline_at_ms, admitted.deadline_at_ms);
        assert_eq!(lease.phase, OpExecPhase::Executing);
        if kind == MajorOpKind::StartAgent {
            assert!(ready_at >= began + delay);
            assert!(
                lease.lease_until_ms <= DateTime::from_system_time(ready_at).timestamp_millis()
            );
        } else {
            // The persisted control clocks are rounded down to whole seconds.
            let completion = began + delay;
            assert!(ready_at + Duration::from_secs(1) >= completion + Duration::from_secs(30));
            assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Idle);
        }
        fixture.database.drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn ledger_hold_does_not_publish_startup_or_replace_its_receipt() {
    let (fixture, receiver) = scoped_receiver().await;
    let h = &fixture.harness;
    let (agent, admitted) =
        prepare_control(&fixture, "startup-ledger-hold", MajorOpKind::StartAgent).await;
    let sandbox = h.store.get_sandbox(&agent.sandbox_id).await.unwrap();
    for attempt in 1..=6 {
        let candidate = fixture.candidate(&agent.id).await;
        receiver.refuse(ReceiverEffect::Open, hold());
        fixture.run(&candidate).await;
        let pending = h.stored(&agent.id).await;
        let lease = fixture.lease(&agent.id).await;
        assert_eq!(pending.status, AgentStatus::Starting);
        assert_eq!(pending.conversation, agent.conversation);
        assert_eq!(pending.work.attempts, attempt);
        assert_eq!(lease.op_id, admitted.op_id);
        assert_eq!(lease.originating_fence(), admitted.originating_fence());
        assert_eq!(lease.deadline_at_ms, admitted.deadline_at_ms);
        assert_eq!(lease.phase, OpExecPhase::Executing);
        assert_eq!(
            h.store.get_sandbox(&agent.sandbox_id).await.unwrap(),
            sandbox
        );
        let ready_at = DateTime::parse_rfc3339_str(&pending.work.ready_at)
            .unwrap()
            .to_system_time();
        let wait = ready_at
            .duration_since(SystemTime::now())
            .unwrap_or_default();
        tokio::time::sleep(wait + Duration::from_millis(20)).await;
        expire_custody_for_takeover(&fixture, &agent, &lease).await;
    }
    let candidate = fixture.candidate(&agent.id).await;
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
    let ready = h.stored(&agent.id).await;
    assert_eq!(ready.status, AgentStatus::Ready);
    assert!(ready.conversation.conversation_id.is_some());
    assert_eq!(ready.work.attempts, 0);
    let mutations = receiver.mutations();
    let opens = mutations
        .iter()
        .filter(|call| matches!(call, HostedMutation::OpenComplete(_)))
        .map(request_identity)
        .collect::<Vec<_>>();
    assert_eq!(opens.len(), 7);
    for pair in opens.windows(2) {
        assert!(pair[0].0 < pair[1].0);
        assert_eq!((&pair[0].1, &pair[0].2), (&pair[1].1, &pair[1].2));
    }
    fixture.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn ledger_hold_reattaches_the_same_retained_conversation() {
    let (fixture, receiver) = scoped_receiver().await;
    let h = &fixture.harness;
    let (agent, _) =
        prepare_control(&fixture, "attachment-ledger-hold", MajorOpKind::StartAgent).await;
    let candidate = fixture.candidate(&agent.id).await;
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
    let original = h.stored(&agent.id).await;
    let original_row = fixture.row(&agent.id).await;
    let target = Harness::<MongoSandboxStore>::target(&original);
    h.registry.install_ownership(fixture.coordinator.clone());
    let worker = AgentWorker::new(
        AgentWorkerDependencies {
            store: h.store.clone(),
            adapter: h.adapter.clone(),
            skills: Arc::new(EmptyAgentSkillResolver),
            registry: h.registry.clone(),
            updates: h.updates.clone(),
            operations: AgentOperationService::new(h.store.clone(), h.registry.clone()),
        },
        AgentWorkerConfig::new("fixture-member", DEPLOYMENT_ID)
            .with_ownership(Some(fixture.coordinator.clone())),
    );
    let connections = worker.scoped_connections(h.store.clone());
    let routing = DispatchRouting::fixture();
    let view = routing.snapshot(tokio::time::Instant::now()).unwrap();
    let scope = view.work_scope().unwrap();
    for attempt in 1..=6 {
        receiver.refuse(ReceiverEffect::Attach, hold());
        let recovered = connections.reconcile_in(&scope, SystemTime::now()).await;
        assert!(!matches!(recovered, Ok(count) if count > 0));
        assert_eq!(receiver.count(ReceiverEffect::Attach), attempt);
        assert_eq!(fixture.row(&agent.id).await, original_row);
        assert!(h.registry.resolve(&target).is_none());
    }
    assert_eq!(
        connections
            .reconcile_in(&scope, SystemTime::now())
            .await
            .unwrap(),
        1
    );
    assert!(h.registry.resolve(&target).is_some());
    assert_eq!(fixture.row(&agent.id).await, original_row);
    assert_eq!(receiver.count(ReceiverEffect::Open), 1);
    assert_eq!(receiver.count(ReceiverEffect::Attach), 7);
    fixture.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn ledger_hold_paths_release_leases_keep_identity_and_advance_only_after_success() {
    use mongodb::bson::doc;

    for (kind, effect, terminal) in [
        (
            MajorOpKind::StopAgent,
            ReceiverEffect::Stop,
            AgentStatus::Stopped,
        ),
        (
            MajorOpKind::DeleteAgent,
            ReceiverEffect::Purge,
            AgentStatus::Deleted,
        ),
    ] {
        let (fixture, receiver) = scoped_receiver().await;
        let h = &fixture.harness;
        let (initial, admitted) = prepare_control(&fixture, "ledger-hold", kind).await;
        let parent = h.store.get_sandbox(&initial.sandbox_id).await.unwrap();
        let tail = h
            .store
            .agent_log_entry(&initial.id, initial.conversation.last_seq)
            .await
            .unwrap()
            .unwrap();
        let digest =
            crate::store::MongoSandboxStore::agent_control_retry_tail_digest(&tail).unwrap();
        let first_call = receiver.count(effect);
        for (attempt, delay) in [30, 60, 120, 240, 300, 300].into_iter().enumerate() {
            let ready = fixture.candidate(&initial.id).await;
            receiver.refuse(
                effect,
                AdapterError::RuntimeLedgerHold("synthetic ledger hold".into()),
            );
            fixture.run(&ready).await;
            let held = h.stored(&initial.id).await;
            let lease = fixture.lease(&initial.id).await;
            let row = fixture.row(&initial.id).await;
            let retry = row.get_document("agent_control_retry").unwrap();
            assert_eq!(held.status, initial.status);
            assert_eq!(held.conversation, initial.conversation);
            assert_eq!(lease.op_id, admitted.op_id);
            assert_eq!(lease.originating_fence(), admitted.originating_fence());
            assert_eq!(lease.deadline_at_ms, admitted.deadline_at_ms);
            assert_eq!(lease.phase, OpExecPhase::Executing);
            assert_eq!(held.work.attempts, (attempt + 1) as u32);
            assert_eq!(retry.get_str("operation_id").unwrap(), admitted.op_id);
            assert_eq!(
                retry.get_i64("tail_seq").unwrap(),
                i64::try_from(tail.seq).unwrap()
            );
            assert_eq!(
                retry.get_str("failure_class").unwrap(),
                "agent_cleanup_receiver_unavailable"
            );
            assert_eq!(
                retry.get_binary_generic("tail_digest").unwrap(),
                &digest.bytes
            );
            assert_eq!(
                due(&held)
                    .duration_since(SystemTime::UNIX_EPOCH)
                    .unwrap()
                    .as_secs()
                    - layer2_core::seconds_from_rfc3339(&held.updated_at).unwrap(),
                delay
            );
            assert_eq!(receiver.count(effect), first_call + attempt + 1);
            assert_eq!(
                h.store.get_sandbox(&initial.sandbox_id).await.unwrap(),
                parent
            );
            assert_eq!(fixture.run(&ready).await, ScheduleOutcome::Idle);
            assert_eq!(receiver.count(effect), first_call + attempt + 1);
            let at = layer2_core::now_rfc3339();
            let changed = fixture.database.collection::<mongodb::bson::Document>("agents")
                .update_one(doc! {
                    "_id": initial.id.as_str(),
                    "op_lease.op_id": &lease.op_id,
                    "op_lease.op_fence": i64::try_from(lease.op_fence).unwrap(),
                    "work_ready_at": &held.work.ready_at,
                }, doc! {"$set": {
                    "work_ready_at": &at, "record.work.ready_at": &at,
                    "op_lease.lease_until_ms": mongodb::bson::DateTime::now().timestamp_millis() - 1,
                }})
                .await.unwrap();
            assert_eq!(changed.modified_count, 1);
        }
        let next = fixture.candidate(&initial.id).await;
        assert_eq!(fixture.run(&next).await, ScheduleOutcome::Completed);
        let settled = h.stored(&initial.id).await;
        assert_eq!(settled.status, terminal);
        assert_eq!(settled.work.attempts, 0);
        let calls = receiver
            .calls
            .lock()
            .unwrap()
            .iter()
            .filter(|call| call.effect == effect)
            .skip(first_call)
            .cloned()
            .collect::<Vec<_>>();
        assert_eq!(calls.len(), 7);
        for pair in calls.windows(2) {
            assert!(pair[0].fence < pair[1].fence);
            assert_eq!(pair[0].operation, pair[1].operation);
            assert_eq!(pair[0].digest, pair[1].digest);
        }
        fixture.database.drop().await.unwrap();
    }
}

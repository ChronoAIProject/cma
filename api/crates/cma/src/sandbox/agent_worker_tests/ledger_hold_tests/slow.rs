use super::super::connection_recovery_cases::RetainedConnectionFixture;
use super::super::sdk_conformance_tests::command_worker_for_startup;
use super::*;
use crate::store::agent_log_segments::startup_failure::tests::configure_funding;
use crate::store::MongoSandboxStore;
use cma_core_store::agent_command_store::AgentCommandStore;
use layer2_core::agent_ownership::AgentPlacementTarget;
use layer2_core::ids::AgentCommandId;
use layer2_core::sandbox::store::{AGENT_RUNTIME_LEDGER_HOLD, AGENT_RUNTIME_LEDGER_HOLD_DETAIL};
use layer2_core::sandbox::{AgentLogEntry, TypedFailure};
use mongodb::bson::{doc, DateTime, Document};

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
        let initial_history = h.store.agent_log(&agent.id, 0, 100).await.unwrap();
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
        let mut expected_conversation = agent.conversation.clone();
        if kind != MajorOpKind::StartAgent {
            expected_conversation.last_seq += 1;
            let marker = AgentLogEntry {
                agent_id: agent.id.clone(),
                seq: expected_conversation.last_seq,
                appended_at: pending.updated_at.clone(),
                kind: AgentLogKind::ControlOperationFailed {
                    op_kind: kind,
                    op_id: admitted.op_id.clone(),
                    originating_fence: admitted.originating_fence(),
                    failure: TypedFailure {
                        class: AGENT_RUNTIME_LEDGER_HOLD.into(),
                        detail: AGENT_RUNTIME_LEDGER_HOLD_DETAIL.into(),
                    },
                },
            };
            let history = h.store.agent_log(&agent.id, 0, 100).await.unwrap();
            assert_eq!(
                &history[..initial_history.len()],
                initial_history.as_slice()
            );
            assert_eq!(&history[initial_history.len()..], &[marker]);
        }
        assert_eq!(pending.conversation, expected_conversation);
        assert_eq!(pending.work.attempts, 1);
        assert_eq!(lease.op_id, admitted.op_id);
        assert_eq!(lease.originating_fence(), admitted.originating_fence());
        assert_eq!(lease.deadline_at_ms, admitted.deadline_at_ms);
        assert_eq!(lease.phase, OpExecPhase::Executing);
        if kind == MajorOpKind::StartAgent {
            let refused_at_ms = receiver
                .delayed_mutation_refused_at_ms
                .lock()
                .unwrap()
                .unwrap();
            let ready_at_ms = DateTime::from_system_time(ready_at).timestamp_millis();
            // The server time sample and elapsed duration are each truncated to milliseconds.
            assert!(
                ready_at_ms + 1 >= refused_at_ms + 250,
                "startup retry at {ready_at_ms} must include the full delay after refusal at {refused_at_ms}"
            );
            assert!(lease.lease_until_ms <= ready_at_ms);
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
    let (startup, receiver) = scoped_receiver().await;
    let fixture = RetainedConnectionFixture::from_scope(startup);
    let startup = &fixture.scope;
    let h = &startup.harness;
    h.backend.record_receiver_observations();
    configure_funding(&startup.database, &h.workspace.owner).await;
    let agent = h
        .admit_with_first_message("attachment-ledger-hold", vec![], Some("synthetic input"))
        .await;
    let candidate = startup.candidate(&agent.id).await;
    assert_eq!(startup.run(&candidate).await, ScheduleOutcome::Completed);
    let ready = h.stored(&agent.id).await;
    let target = LiveAgentTarget {
        agent_id: ready.id.clone(),
        conversation_id: ready.conversation.conversation_id.unwrap(),
        runtime_generation: ready.conversation.runtime_generation.unwrap(),
    };
    assert!(h.registry.target_is_attached(&target));
    assert_eq!(fixture.reconcile().await.unwrap(), 0);
    let authority = startup
        .coordinator
        .acquire_target(&AgentPlacementTarget {
            agent_id: agent.id.clone(),
            sandbox_id: agent.sandbox_id.clone(),
        })
        .await
        .unwrap()
        .unwrap();
    let command = startup
        .database
        .collection::<Document>("agent_commands")
        .find_one(doc! {"agent_id": agent.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    let id = AgentCommandId(command.get_str("_id").unwrap().to_owned());
    let worker = command_worker_for_startup(h, "ledger-hold-command").await;
    authority
        .run(worker.run_scheduled(&id))
        .await
        .unwrap()
        .unwrap();
    let working = h.stored(&agent.id).await;
    assert_eq!(working.status, AgentStatus::Working);
    assert!(working.conversation.active_turn.is_some());
    let original_command = h.store.get_command(&id).await.unwrap().unwrap();
    let original_row = startup.row(&agent.id).await;
    h.registry.detach_owner(&authority.token);
    assert!(h.registry.resolve(&target).is_none());
    let original_attempts = receiver.count(ReceiverEffect::Attach);
    for attempt in 1..=6 {
        receiver.refuse(ReceiverEffect::Attach, hold());
        let recovered = fixture.reconcile().await;
        assert!(!matches!(recovered, Ok(count) if count > 0));
        assert_eq!(
            receiver.count(ReceiverEffect::Attach),
            original_attempts + attempt
        );
        assert_eq!(startup.row(&agent.id).await, original_row);
        assert_eq!(
            h.store.get_command(&id).await.unwrap().unwrap(),
            original_command
        );
        assert!(h.registry.resolve(&target).is_none());
    }
    assert_eq!(fixture.reconcile().await.unwrap(), 1);
    assert!(h.registry.resolve(&target).is_some());
    assert_eq!(startup.row(&agent.id).await, original_row);
    assert_eq!(
        h.store.get_command(&id).await.unwrap().unwrap(),
        original_command
    );
    assert_eq!(h.backend.prompt_acceptances().len(), 1);
    assert_eq!(receiver.count(ReceiverEffect::Open), 1);
    assert_eq!(
        receiver.count(ReceiverEffect::Attach),
        original_attempts + 7
    );
    startup.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn ledger_hold_paths_release_leases_keep_identity_and_advance_only_after_success() {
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
        let digest = MongoSandboxStore::agent_control_retry_tail_digest(&tail).unwrap();
        let initial_history = h.store.agent_log(&initial.id, 0, 100).await.unwrap();
        let mut control_marker = None;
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
            let mut conversation = initial.conversation.clone();
            conversation.last_seq = tail.seq + 1;
            assert_eq!(held.conversation, conversation);
            assert_eq!(lease.op_id, admitted.op_id);
            assert_eq!(lease.originating_fence(), admitted.originating_fence());
            assert_eq!(lease.deadline_at_ms, admitted.deadline_at_ms);
            assert_eq!(lease.phase, OpExecPhase::Executing);
            assert_eq!(held.work.attempts, (attempt + 1) as u32);
            assert_eq!(retry.get_str("operation_id").unwrap(), admitted.op_id);
            let (prior_tail, prior_digest) = control_marker
                .as_ref()
                .map_or((&tail, &digest), |(entry, digest)| (entry, digest));
            assert_eq!(
                retry.get_i64("tail_seq").unwrap(),
                i64::try_from(prior_tail.seq).unwrap()
            );
            assert_eq!(
                retry.get_str("failure_class").unwrap(),
                AGENT_RUNTIME_LEDGER_HOLD
            );
            assert_eq!(
                retry.get_binary_generic("tail_digest").unwrap(),
                &prior_digest.bytes
            );
            let (marker, marker_digest) = control_marker.get_or_insert_with(|| {
                let marker = AgentLogEntry {
                    agent_id: initial.id.clone(),
                    seq: tail.seq + 1,
                    appended_at: held.updated_at.clone(),
                    kind: AgentLogKind::ControlOperationFailed {
                        op_kind: kind,
                        op_id: admitted.op_id.clone(),
                        originating_fence: admitted.originating_fence(),
                        failure: TypedFailure {
                            class: AGENT_RUNTIME_LEDGER_HOLD.into(),
                            detail: AGENT_RUNTIME_LEDGER_HOLD_DETAIL.into(),
                        },
                    },
                };
                let digest = MongoSandboxStore::agent_control_retry_tail_digest(&marker).unwrap();
                (marker, digest)
            });
            let history = h.store.agent_log(&held.id, 0, 100).await.unwrap();
            assert_eq!(
                &history[..initial_history.len()],
                initial_history.as_slice()
            );
            assert_eq!(
                &history[initial_history.len()..],
                std::slice::from_ref(&*marker)
            );
            assert_eq!(
                retry.get_i64("published_tail_seq").unwrap(),
                i64::try_from(marker.seq).unwrap()
            );
            assert_eq!(
                retry.get_binary_generic("published_tail_digest").unwrap(),
                &marker_digest.bytes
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

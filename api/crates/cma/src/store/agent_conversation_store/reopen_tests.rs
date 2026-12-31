use super::*;
use crate::store::sandbox_maintenance::mongo_integration_tests::{database, fixture};
use crate::store::sandbox_mongo_integration_tests::native_home_fixture::native_home;
use crate::store::work_claim_authority::LEDGER_MAINTENANCE_FIELD;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::{
    AgentConversationStore, AgentLogStore, AgentReopenGuard, AgentStore, ReopenRefusalFence,
    SandboxLifecycleAgentMutation, SandboxLifecycleAgentScope, SandboxLifecycleExecutionStore,
    SandboxLifecycleMutation, SandboxMutationGuard, SandboxStore,
};
use layer2_core::sandbox::{
    AgentConversationError, AgentEffect, AgentLogKind, AgentMessageAssembly, AgentStatus,
    AgentUpdateRecorder, AgentWorkReceipt, DurableAgentUpdateRecorder, SandboxEventKind,
    SandboxHomeRecovery, SandboxRuntimeUpdateRequest, SandboxRuntimeUpdateState, SandboxStatus,
    TypedFailure,
};
use layer3_adapter::{
    ConversationUpdate, ReleasedRuntime, RuntimeOutputReceipt, RuntimeOutputSource,
};
use std::sync::Arc;
#[path = "reopen_machine_tests.rs"]
mod machine;
#[path = "reopen_owner_tests.rs"]
mod ownership;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn reopen_output_mongo_fences_parent_and_preserves_receipts_on_publication() {
    for count in [0, 2, 3] {
        run_case(count, false, false).await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn runtime_update_reopen_refusal_mongo_fences_checkpoint_owner_and_claim() {
    run_case(2, true, false).await;
}

async fn run_case(count: usize, park: bool, machine: bool) {
    let (client, name, mut store) = database().await;
    let (mut parent, mut agent) = fixture(&store, "sbx_reopen_output").await;
    let home = native_home(&parent.id);
    let home_identity = home.attachment().unwrap().identity().unwrap();
    parent.lifecycle.home = Some(Box::new(home));
    let runtime = parent.runtime.as_mut().unwrap();
    runtime.runtime_id = "agent-sandbox:member:sandbox-uid".into();
    runtime.boot_id = Some("a".repeat(32));
    let released = if machine {
        Some(machine::setup_release(&client.database(&name), &mut store, &mut parent).await)
    } else {
        None
    };
    let fixture_target = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
    let target = released
        .as_ref()
        .and_then(|value| value.machine.as_deref())
        .unwrap_or(&fixture_target);
    let (store, authority) = ownership::setup(store, &agent, count).await;
    ownership::under(authority.as_ref(), async {
        let at = layer2_core::now_rfc3339();
        let native = agent.conversation.conversation_id.clone().unwrap();
        let original = parent.runtime.as_ref().unwrap().runtime_version.clone();
        parent.lifecycle.runtime_update = Some(SandboxRuntimeUpdateState {
            checked_at: at.clone(),
            observed_version: original.clone(),
            request: Some(SandboxRuntimeUpdateRequest {
                target_version: target.into(),
                requested_at: at.clone(),
                automatic: false,
                started_at: Some(at.clone()),
                completed_at: None,
                failed_at: None,
                failure: None,
                retained_transition: None,
            }),
        });
        let now = std::time::SystemTime::now();
        let admitted_ms = mongodb::bson::DateTime::from_system_time(now).timestamp_millis();
        let mut operation = ActiveOpLease::successor(
            parent.operation_lease(),
            "reopen-image-update".into(),
            MajorOpKind::UpdateSandboxImage,
            "reopen-worker".into(),
            admitted_ms,
        )
        .unwrap();
        operation.lease_until_ms = operation.deadline_at_ms;
        // Seed the admitted manual update after the replacement has reopened.
        parent
            .transition(SandboxStatus::Rotating, at.clone(), None)
            .unwrap();
        parent.hydrate_operation_lease(Some(operation.clone()));
        parent.lifecycle.rollback_image = Some(original.clone());
        parent.lifecycle.home_recovery = Some(Box::new(SandboxHomeRecovery {
            home_identity,
            source_generation: 1,
            resume_pause: None,
        }));
        let replacement = parent.runtime.as_mut().unwrap();
        replacement.provision_generation = Some(2);
        replacement.runtime_version = target.into();
        replacement.boot_id = Some("b".repeat(32));
        replacement.bound_at = at.clone();
        parent.lifecycle.runtime_generation_high_water = 2;
        parent.work.settle(at.clone());
        parent.validate().unwrap();
        agent.status = AgentStatus::Paused;
        let mut fields = crate::store::sandboxes::sandbox_replacement_fields(&parent).unwrap();
        fields.insert(
            "op_lease",
            mongodb::bson::serialize_to_bson(&operation).unwrap(),
        );
        fields.insert("rollback_image", original);
        fields.insert("runtime_generation", 2_i64);
        store
            .sandboxes
            .update_one(doc! {"_id":parent.id.as_str()}, doc! {"$set": fields})
            .await
            .unwrap();
        store
            .agents
            .update_one(
                doc! {"_id":agent.id.as_str()},
                doc! {"$set":crate::store::agents::agent_replacement_fields(&agent).unwrap()},
            )
            .await
            .unwrap();
        let guard = AgentReopenGuard {
            owner_restart: None,
            sandbox: SandboxMutationGuard::capture(&parent),
            agent_fence: agent.operation_fence(),
            native_conversation_id: native.clone(),
            runtime_generation: 2,
        };
        let (acks, _) = tokio::sync::mpsc::channel(1);
        let output_with_ack = |cursor, acknowledgements| ConversationUpdate::RuntimeOutput {
            receipt: RuntimeOutputReceipt::new(
                RuntimeOutputSource {
                    stream_id: "d99003d1-0c3c-46cd-aa47-9bbdbed50b12".into(),
                    cursor,
                    native_conversation_id: native.clone(),
                    payload_sha256: format!("{cursor:064x}"),
                },
                acknowledgements,
            ),
            update: None,
        };
        let output = |cursor| output_with_ack(cursor, acks.clone());
        let recorder = DurableAgentUpdateRecorder::new(Arc::new(store.clone()));
        let mut assembly = AgentMessageAssembly::default();
        if park {
            assert_eq!(
                recorder
                    .record_reopen_update(&agent.id, &guard, &mut assembly, &output(3), at.clone())
                    .await,
                Err(AgentConversationError::ReopenOutputDiscontinuity)
            );
            assert!(store
                .agent_message_checkpoint(&agent.id)
                .await
                .unwrap()
                .is_none());
            recorder
                .record_reopen_update(&agent.id, &guard, &mut assembly, &output(1), at.clone())
                .await
                .unwrap();
            assert_eq!(
                recorder
                    .record_reopen_update(&agent.id, &guard, &mut assembly, &output(3), at.clone())
                    .await,
                Err(AgentConversationError::ReopenOutputDiscontinuity)
            );
            prove_refusal_fences(
                &store,
                &parent,
                &agent,
                authority.as_ref().unwrap(),
                released.as_ref(),
            )
            .await;
            return;
        }
        // A transaction that read the parent before startup receipt publication
        // cannot subsequently replace its lease from that stale snapshot.
        let mut stale = client.start_session().await.unwrap();
        crate::store::sandbox_mongo::start_transaction(&mut stale)
            .await
            .unwrap();
        store
            .sandboxes
            .find_one(doc! {"_id":parent.id.as_str()})
            .session(&mut stale)
            .await
            .unwrap();
        recorder
            .record_reopen_update(&agent.id, &guard, &mut assembly, &output(1), at.clone())
            .await
            .unwrap();
        assert!(store
            .sandboxes
            .update_one(
                doc! {"_id":parent.id.as_str()},
                doc! {"$inc":{"agent_conversation_reopen_fence":1_i64}}
            )
            .session(&mut stale)
            .await
            .is_err());
        let _ = stale.abort_transaction().await;
        assert_eq!(
            store.get_agent(&agent.id).await.unwrap(),
            Some(agent.clone())
        );
        let held = store
            .agent_message_checkpoint(&agent.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(held.runtime_generation, 2);
        let log_before_hold = store.agent_log(&agent.id, 0, 200).await.unwrap();
        let hold = doc! { "phase": "requested" };
        let mut fields = doc! {};
        fields.insert(LEDGER_MAINTENANCE_FIELD, hold.clone());
        let parent_id = doc! { "_id": parent.id.as_str() };
        // The guard was captured before the hold and no WorkAuthority scope is active.
        assert!(!layer2_core::sandbox::store::WorkAuthority::active());
        assert_eq!(
            store
                .sandboxes
                .update_one(parent_id.clone(), doc! { "$set": fields })
                .await
                .unwrap()
                .matched_count,
            1,
        );
        let (sender, mut acknowledgements) = tokio::sync::mpsc::channel(1);
        let refused = recorder
            .record_reopen_update(
                &agent.id,
                &guard,
                &mut AgentMessageAssembly::default(),
                &output_with_ack(2, sender),
                at.clone(),
            )
            .await;
        assert_eq!(
            refused,
            Err(AgentConversationError::Unavailable(
                "conversation changed during every commit attempt".into(),
            ))
        );
        assert!(acknowledgements.try_recv().is_err());
        assert_eq!(
            store.agent_message_checkpoint(&agent.id).await.unwrap(),
            Some(held.clone())
        );
        assert_eq!(
            store.agent_log(&agent.id, 0, 200).await.unwrap(),
            log_before_hold
        );
        assert_eq!(
            store.get_agent(&agent.id).await.unwrap(),
            Some(agent.clone())
        );
        let persisted = store
            .sandboxes
            .find_one(parent_id.clone())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            persisted.get_document(LEDGER_MAINTENANCE_FIELD).unwrap(),
            &hold
        );
        let mut fields = doc! {};
        fields.insert(LEDGER_MAINTENANCE_FIELD, "");
        store
            .sandboxes
            .update_one(parent_id, doc! { "$unset": fields })
            .await
            .unwrap();
        let mut obsolete = guard.clone();
        obsolete.sandbox.op_lease.as_mut().unwrap().op_fence += 1;
        assert!(recorder
            .record_reopen_update(&agent.id, &obsolete, &mut assembly, &output(1), at.clone())
            .await
            .is_err());
        let mut rollback = guard.clone();
        rollback.sandbox.op_lease.as_mut().unwrap().phase = OpExecPhase::FencingRollback;
        assert!(recorder
            .record_reopen_update(&agent.id, &rollback, &mut assembly, &output(1), at.clone())
            .await
            .is_err());
        assert_eq!(
            store.agent_message_checkpoint(&agent.id).await.unwrap(),
            Some(held)
        );
        recorder
            .record_reopen_update(
                &agent.id,
                &guard,
                &mut AgentMessageAssembly::default(),
                &output(1),
                at.clone(),
            )
            .await
            .unwrap();
        let mut next_parent = parent.clone();
        next_parent.lifecycle.rollback_image = None;
        next_parent.lifecycle.home_recovery = None;
        next_parent
            .lifecycle
            .runtime_update
            .as_mut()
            .unwrap()
            .request
            .as_mut()
            .unwrap()
            .completed_at = Some(at.clone());
        next_parent
            .transition(SandboxStatus::Active, at.clone(), None)
            .unwrap();
        let mut ready = agent.clone();
        ready.conversation.runtime_generation = Some(2);
        ready
            .work
            .receipts
            .retain(|receipt| receipt.effect != AgentEffect::OpenConversation);
        ready.work.receipts.push(AgentWorkReceipt {
            effect: AgentEffect::OpenConversation,
            operation_id: format!("agent:{}:open:v1", agent.id),
            request_sha256: "a".repeat(64),
            completed_at: at.clone(),
        });
        ready
            .transition(AgentStatus::Ready, at.clone(), None)
            .unwrap();
        ready.conversation.last_seq += 2;
        let mutation = SandboxLifecycleMutation {
            guard: SandboxMutationGuard::capture(&parent),
            sandbox: next_parent,
            agents: vec![SandboxLifecycleAgentMutation {
                expected_revision: agent.revision,
                agent: ready.clone(),
                logs: vec![
                    AgentLogKind::ConversationOpened {
                        conversation_id: native.clone(),
                        runtime_generation: 2,
                    },
                    AgentLogKind::StatusChanged {
                        from: AgentStatus::Paused,
                        to: AgentStatus::Ready,
                    },
                ],
            }],
            agent_scope: SandboxLifecycleAgentScope::RestoreParticipants,
            appended_at: at.clone(),
            events: vec![
                SandboxEventKind::AgentStatusChanged {
                    agent_id: agent.id.clone(),
                    from: AgentStatus::Paused,
                    to: AgentStatus::Ready,
                },
                SandboxEventKind::StatusChanged {
                    from: SandboxStatus::Rotating,
                    to: SandboxStatus::Active,
                },
                SandboxEventKind::Rotated {
                    runtime_version: target.into(),
                },
            ],
        };
        let successor = ownership::publish(&store, mutation, authority.as_ref()).await;
        let checkpoint = store
            .agent_message_checkpoint(&agent.id)
            .await
            .unwrap()
            .unwrap();
        assert!(checkpoint.matches(&ready));
        assert_eq!(checkpoint.output.unwrap().cursor, 1);
        ownership::under(
            successor.as_ref(),
            recorder.record_update(
                &agent.id,
                2,
                &mut AgentMessageAssembly::default(),
                &output(2),
                at.clone(),
            ),
        )
        .await
        .unwrap();
        assert_eq!(
            store.agent_log(&agent.id, 0, 200).await.unwrap().len() as u64,
            ready.conversation.last_seq
        );
        assert_eq!(
            store
                .get_sandbox(&parent.id)
                .await
                .unwrap()
                .unwrap()
                .runtime,
            parent.runtime
        );
    })
    .await;
    client.database(&name).drop().await.unwrap();
}

async fn prove_refusal_fences(
    store: &MongoSandboxStore,
    parent: &layer2_core::sandbox::Sandbox,
    agent: &layer2_core::sandbox::Agent,
    authority: &layer2_core::agent_ownership::Authority,
    released: Option<&ReleasedRuntime>,
) {
    use layer2_core::agent_ownership::OwnershipStore;
    let at = layer2_core::now_rfc3339();
    let failure = TypedFailure {
        class: "terminal_validation".into(),
        detail: "retained conversation output is discontinuous".into(),
    };
    let mut parked = parent.clone();
    let lease = parent.in_flight_operation().unwrap();
    parked
        .park_failed_runtime_update(failure, lease, at.clone())
        .unwrap();
    let mutation = SandboxLifecycleMutation {
        guard: SandboxMutationGuard::capture(parent),
        sandbox: parked.clone(),
        agents: Vec::new(),
        agent_scope: SandboxLifecycleAgentScope::Touched,
        appended_at: at,
        events: Vec::new(),
    };
    let mut fence = ReopenRefusalFence {
        agent_id: agent.id.clone(),
        agent_revision: agent.revision,
        checkpoint: None,
        owner: Some(authority.token.clone()),
        released: released.cloned(),
    };
    assert_eq!(
        store
            .park_sandbox_reopen_refusal(mutation.clone(), fence.clone())
            .await,
        Err(SandboxStoreError::Conflict)
    );
    fence.checkpoint = store
        .agent_message_checkpoint(&agent.id)
        .await
        .unwrap()
        .map(Box::new);
    let mut stale_claim = mutation.clone();
    stale_claim.guard.op_lease.as_mut().unwrap().op_fence += 1;
    assert_eq!(
        store
            .park_sandbox_reopen_refusal(stale_claim, fence.clone())
            .await,
        Err(SandboxStoreError::Conflict)
    );
    let owners = store.agent_ownership.as_ref().unwrap();
    owners.release(&authority.token).await.unwrap();
    owners
        .heartbeat(&authority.token.instance_id, true)
        .await
        .unwrap();
    let target = store.fixture_agent_placement(agent).await;
    assert_eq!(target.sandbox_id, parent.id);
    let membership = owners.membership().await.unwrap();
    let member =
        crate::agent_manager::shard_router::preferred_member(&target.sandbox_id, &membership)
            .unwrap()
            .unwrap();
    let successor = owners
        .acquire(&agent.id, &member.instance_id)
        .await
        .unwrap()
        .unwrap()
        .token;
    assert!(successor.epoch > authority.token.epoch);
    assert_eq!(
        store
            .park_sandbox_reopen_refusal(mutation.clone(), fence.clone())
            .await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(
        store.get_sandbox(&parent.id).await.unwrap().unwrap(),
        *parent
    );
    fence.owner = Some(successor);
    machine::assert_stale_release_refused(store, &mutation, &fence).await;
    // A fresh reader sees the same checkpoint and can park under its new epoch.
    store
        .park_sandbox_reopen_refusal(mutation, fence)
        .await
        .unwrap();
    assert_eq!(
        store.get_sandbox(&parent.id).await.unwrap().unwrap(),
        parked
    );
    // The worker resumes the rollback only from the stored phase and its cause.
    let row = store
        .sandboxes
        .find_one(doc! {"_id": parent.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    let operation = row.get_document("op_lease").unwrap();
    assert_eq!(operation.get_str("phase").unwrap(), "fencing_rollback");
    assert_eq!(operation.get_str("op_id").unwrap(), lease.op_id);
    assert_eq!(row.get_str("op_rollback_cause").unwrap(), "effect_refused");
    assert_eq!(store.get_agent(&agent.id).await.unwrap().unwrap(), *agent);
}

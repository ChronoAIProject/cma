use super::*;
use crate::sandbox::agent_worker::ScheduleOutcome;
use crate::sandbox::agent_worker_tests::ledger_hold_tests::scoped_receiver;
use crate::sandbox::agent_worker_tests::{
    connection_recovery_cases::RetainedConnectionFixture,
    sdk_conformance_tests::command_worker_for_startup,
    startup_failure_tests::pending_startup_command,
};
use layer2_core::agent_ownership::AgentPlacementTarget;
use layer2_core::sandbox::lifecycle::MajorOpKind;
use layer2_core::sandbox::{AgentConversationError, AgentMessageAssembly};
use layer3_adapter::hosted::HostedMutation;
use layer3_adapter::{
    ConversationUpdate, PromptIdentity, PromptResponse, RuntimeOutputReceipt, RuntimeOutputSource,
    TurnStopReason,
};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn full_stop_count_reserve_preserves_active_turn_until_owner_cleanup() {
    cleanup(false, false).await;
}
#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn full_stop_byte_reserve_preserves_active_turn_until_owner_cleanup() {
    cleanup(true, false).await;
}
#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn native_settlement_near_stop_count_ceiling_still_deletes_original_runtime() {
    cleanup(false, true).await;
}
#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn native_settlement_near_stop_byte_ceiling_still_deletes_original_runtime() {
    cleanup(true, true).await;
}

async fn cleanup(bytes: bool, settled: bool) {
    let (scope, receiver) = scoped_receiver().await;
    let fixture = RetainedConnectionFixture::from_scope(scope);
    let scope = &fixture.scope;
    let h = &scope.harness;
    let (agent, command) = pending_startup_command(scope, "capacity-final-reserve").await;
    let candidate = scope.candidate(&agent.id).await;
    assert_eq!(scope.run(&candidate).await, ScheduleOutcome::Completed);
    assert_eq!(fixture.reconcile().await.unwrap(), 1);
    let authority = scope
        .coordinator
        .acquire_target(&AgentPlacementTarget {
            agent_id: agent.id.clone(),
            sandbox_id: agent.sandbox_id.clone(),
        })
        .await
        .unwrap()
        .unwrap();
    let worker = command_worker_for_startup(h, "capacity-fixture-command").await;
    authority
        .run(worker.run_scheduled(&command))
        .await
        .unwrap()
        .unwrap();
    let working = h.stored(&agent.id).await;
    assert_eq!(working.status, AgentStatus::Working);
    assert!(working.conversation.active_turn.is_some());
    assert_eq!(h.backend.prompt_acceptances().len(), 1);
    let full = crate::store::fill_agent_capacity_to_fixture(
        h.store.as_ref(),
        working,
        (!bytes).then_some(if settled { 10_060 } else { 10_064 }),
        bytes.then_some(crate::store::AGENT_STOP_CAPACITY_BYTES - if settled { 4096 } else { 0 }),
    )
    .await;
    let (acks, mut acknowledged) = tokio::sync::mpsc::channel(1);
    let update = ConversationUpdate::RuntimeOutput {
        receipt: RuntimeOutputReceipt::new(
            RuntimeOutputSource {
                stream_id: "a6111111-1111-4111-8111-111111111111".into(),
                cursor: 1,
                native_conversation_id: full.conversation.conversation_id.clone().unwrap(),
                payload_sha256: "f".repeat(64),
            },
            acks,
        ),
        update: Some(
            Box::new(ConversationUpdate::TurnEndedForPrompt {
                prompt_id: PromptIdentity::new(
                    full.conversation.conversation_id.as_deref().unwrap(),
                    full.conversation.runtime_generation.unwrap(),
                    full.conversation.active_turn.unwrap(),
                ),
                response: PromptResponse::new(TurnStopReason::EndTurn),
            })
            .into(),
        ),
    };
    let started = std::time::Instant::now();
    let result = crate::sandbox::record_update_for_test(
        h.updates.as_ref(),
        &agent.id,
        full.conversation.runtime_generation.unwrap(),
        &mut AgentMessageAssembly::default(),
        update,
    )
    .await;
    let current = h.stored(&agent.id).await;
    let effects_before = receiver.mutations().len();
    if settled {
        result.unwrap();
        assert_eq!(acknowledged.recv().await.unwrap().cursor, 1);
        assert_eq!(current.status, AgentStatus::Failed);
        assert!(current.conversation.active_turn.is_none());
    } else {
        assert_eq!(result, Err(AgentConversationError::CapacityExceeded));
        assert!(acknowledged.try_recv().is_err());
        assert_eq!(current, full);
        assert_eq!(current.status, AgentStatus::Working);
        h.store
            .schedule_agent_stop(layer2_core::sandbox::store::AgentStopRequest {
                target: AgentControlTarget::from(&current),
                reason: AgentStopReason::Owner,
                requested_at: rfc3339_at(SystemTime::now()),
            })
            .await
            .unwrap();
        let stop = scope.lease(&agent.id).await;
        assert_eq!(stop.op_kind, MajorOpKind::StopAgent);
        assert_eq!(scope.run(&candidate).await, ScheduleOutcome::Completed);
        assert_eq!(h.stored(&agent.id).await.status, AgentStatus::Stopped);
    }
    let current = h.stored(&agent.id).await;
    h.store
        .schedule_agent_delete(AgentDeleteRequest {
            target: AgentControlTarget::from(&current),
            requested_at: rfc3339_at(SystemTime::now()),
        })
        .await
        .unwrap();
    let delete = scope.lease(&agent.id).await;
    assert_eq!(delete.op_kind, MajorOpKind::DeleteAgent);
    assert_eq!(scope.run(&candidate).await, ScheduleOutcome::Completed);
    let deleted = h.stored(&agent.id).await;
    assert_eq!(deleted.status, AgentStatus::Deleted);
    assert_eq!(scope.run(&candidate).await, ScheduleOutcome::Idle);
    assert_eq!(
        deleted.conversation.conversation_id,
        full.conversation.conversation_id
    );
    let effects = receiver.mutations();
    let slot = AgentSlot::new(agent.id.as_str());
    match &effects[effects_before..] {
        [HostedMutation::PurgeSlot(purge)] if settled => assert_eq!(purge.request.slot, slot),
        [HostedMutation::Stop(stop), HostedMutation::PurgeSlot(purge)] => {
            assert_eq!(stop.request.slot, slot);
            assert_eq!(purge.request.slot, slot);
            assert!(purge.authority_fence >= stop.authority_fence);
        }
        other => panic!("unexpected cleanup effect count: {}", other.len()),
    }
    let snapshot = h.backend.snapshot(&h.runtime).await.unwrap();
    assert!(!snapshot
        .homes
        .contains_key(&AgentSlot::new(agent.id.to_string())));
    assert!(!snapshot
        .worktrees
        .contains_key(&("project".into(), "wt-1".into())));
    assert!(started.elapsed() < Duration::from_secs(120));
    let client = Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    let reopened = MongoSandboxStore::open(&client, scope.database.name())
        .await
        .unwrap();
    assert_eq!(reopened.get_agent(&agent.id).await.unwrap(), Some(deleted));
    let old_tail = reopened
        .agent_log(&agent.id, full.conversation.last_seq - 1, 1)
        .await
        .unwrap();
    assert!(
        matches!(&old_tail[0].kind,AgentLogKind::ToolOutputReported {output,..} if !output.text.is_empty())
    );
    scope.database.drop().await.unwrap();
}

//! Real recorder progress must not strand a worker's failed reconnect lease.
use super::active_recovery_tests::recorder::Store as RecorderStore;
use super::*;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::store::{
    plan_agent_log_capacity_failure, AgentStartupPublication, AgentWorkMutation, SandboxStoreError,
    MAX_AGENT_LOG_BATCH_SIZE,
};
use layer2_core::sandbox::{
    AgentConversationError, AgentMessageAssembly, AgentUpdateRecorder as _,
};

mod capacity_cleanup_tests;
#[path = "lease_handoff_tests.rs"]
mod lease_handoff_tests;

#[tokio::test]
async fn capacity_failure_refreshes_metadata_and_settles_the_same_claim() {
    let (harness, ready) = ready_with_retained_first_message().await;
    let (claimed, updated) = claimed_after_metadata(&harness, ready).await;
    let plan = capacity_failure_plan(&harness, &claimed, &updated, &updated.updated_at)
        .await
        .unwrap();
    let claim = claimed.operation_lease().unwrap();
    assert_eq!(plan.expected_agent_revision, updated.revision);
    assert_eq!(plan.holder, claim.owner_member);
    assert_eq!(plan.fence, claim.op_fence);

    let mut oversized = plan.clone();
    oversized
        .agent_logs
        .resize(MAX_AGENT_LOG_BATCH_SIZE + 1, plan.agent_logs[0].clone());
    assert_eq!(
        harness.store.commit_agent_work(oversized).await,
        Err(SandboxStoreError::AgentLogCapacityExceeded)
    );
    assert_eq!(harness.stored(&claimed.id).await, updated);
    harness.store.commit_agent_work(plan).await.unwrap();
    let failed = harness.stored(&claimed.id).await;
    assert_eq!(failed.status, AgentStatus::Failed);
    assert!(failed.operation_lease().is_none());
    assert_eq!(
        failed.failure.as_ref().unwrap().class,
        "agent_log_capacity_exceeded"
    );
    let mut conversation = updated.conversation.clone();
    conversation.last_seq += 1;
    conversation
        .first_message
        .as_mut()
        .unwrap()
        .fail_startup(failed.updated_at.clone())
        .unwrap();
    assert_eq!(failed.conversation, conversation);
    assert_eq!(failed.work.receipts, updated.work.receipts);
    assert_eq!(failed.work.cleanup_debt, updated.work.cleanup_debt);
}

#[tokio::test]
async fn capacity_recovery_never_interprets_unknown_commits_or_stale_claims_as_abort() {
    for replace in [false, true] {
        let (harness, ready, _, _) =
            super::first_message_cases::memory_ready_first_message("Retain this input").await;
        let (claimed, updated) = claimed_after_metadata(&harness, ready).await;
        let ambiguous = SandboxStoreError::Unavailable("ambiguous commit".into());
        for (error, detail) in [
            (ambiguous.clone(), ambiguous.to_string()),
            (
                SandboxStoreError::Conflict,
                "conversation changed during every commit attempt".into(),
            ),
        ] {
            let store = RecorderStore::refusing_messages(harness.store.clone(), error);
            let recorder = DurableAgentUpdateRecorder::new(store);
            let update =
                ConversationUpdate::Said(layer3_adapter::SessionUpdate::AvailableCommandsUpdate(
                    layer3_adapter::AvailableCommandsUpdate::new(vec![
                        layer3_adapter::AvailableCommand::new("retry", "Keep this update pending"),
                    ]),
                ));
            assert_eq!(
                recorder
                    .record_update(
                        &claimed.id,
                        updated.conversation.runtime_generation.unwrap(),
                        &mut AgentMessageAssembly::default(),
                        &update,
                        updated.updated_at.clone(),
                    )
                    .await
                    .unwrap_err(),
                AgentConversationError::Unavailable(detail)
            );
            assert_eq!(harness.stored(&claimed.id).await, updated);
        }
        let later = harness.now + Duration::from_secs(31);
        let frozen = capacity_failure_plan(&harness, &claimed, &updated, &updated.updated_at)
            .await
            .unwrap();
        let expected = if replace {
            let successor = put_turn_lease(&harness, updated, "replacement-worker", later).await;
            assert_eq!(
                harness.store.commit_agent_work(frozen).await,
                Err(SandboxStoreError::Conflict)
            );
            successor
        } else {
            updated
        };
        assert!(matches!(
            capacity_failure_plan(&harness, &claimed, &expected, &rfc3339_at(later)).await,
            Err(SandboxStoreError::Conflict)
        ));
        assert_eq!(harness.stored(&claimed.id).await, expected);
    }
}

async fn capacity_failure_plan(
    harness: &Harness,
    claimed: &Agent,
    current: &Agent,
    at: &str,
) -> Result<AgentWorkMutation, SandboxStoreError> {
    let lease = claimed.operation_lease().unwrap();
    let worktree = harness
        .store
        .get_worktree(&current.worktree_id)
        .await?
        .ok_or(SandboxStoreError::NotFound)?;
    plan_agent_log_capacity_failure(
        current,
        &worktree,
        &lease.owner_member,
        lease.op_fence,
        None,
        at,
    )
}

async fn ready_with_retained_first_message() -> (Harness, Agent) {
    use super::startup_scheduling_tests::{claim_memory_startup, memory_startup_receipt};

    let mut harness = Harness::with_upgrade_support(Arc::new(EmptyAgentSkillResolver)).await;
    harness.now = SystemTime::now();
    let admitted = harness.admit("retained-first-input", vec![]).await;
    let claim = claim_memory_startup(&harness, &admitted).await;
    assert!(claim.first_command.is_none());
    let proof = memory_startup_receipt(&harness, &claim).await;
    assert_eq!(
        harness
            .store
            .publish_startup_ready(&claim, &proof, &rfc3339_at(harness.now))
            .await
            .unwrap(),
        AgentStartupPublication::Committed
    );
    let mut ready = harness.stored(&admitted.id).await;
    assert_eq!(ready.status, AgentStatus::Ready);
    let previous = ready.revision;
    // The pre-cutover Agent row carries its undispatched input in the conversation.
    ready.conversation.first_message = Some(
        FirstMessageRecord::new(
            "retained-first-input",
            "Retain this input",
            rfc3339_at(harness.now),
        )
        .unwrap(),
    );
    ready.revision += 1;
    harness
        .store
        .save_agent(previous, ready.clone())
        .await
        .unwrap();
    (harness, ready)
}

async fn claimed_after_metadata(harness: &Harness, ready: Agent) -> (Agent, Agent) {
    let claimed = put_turn_lease(harness, ready, "agent-worker", harness.now).await;
    harness
        .updates
        .record_update(
            &claimed.id,
            claimed.conversation.runtime_generation.unwrap(),
            &mut AgentMessageAssembly::default(),
            &ConversationUpdate::Said(layer3_adapter::SessionUpdate::AvailableCommandsUpdate(
                layer3_adapter::AvailableCommandsUpdate::new(vec![
                    layer3_adapter::AvailableCommand::new("review", "Review worktree"),
                ]),
            )),
            rfc3339_at(harness.now + Duration::from_secs(1)),
        )
        .await
        .unwrap();
    let updated = harness.stored(&claimed.id).await;
    assert!(updated.revision > claimed.revision);
    assert!(updated.conversation.last_seq > claimed.conversation.last_seq);
    (claimed, updated)
}

async fn put_turn_lease(
    harness: &Harness,
    mut agent: Agent,
    holder: &str,
    at: SystemTime,
) -> Agent {
    let previous = agent.revision;
    let lease = ActiveOpLease::successor(
        agent.operation_lease(),
        format!("fixture-turn-{holder}"),
        MajorOpKind::Turn,
        holder.into(),
        i64::try_from(
            at.duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_millis(),
        )
        .unwrap(),
    )
    .unwrap();
    agent.hydrate_operation_lease(Some(lease));
    agent.revision += 1;
    harness
        .store
        .save_agent(previous, agent.clone())
        .await
        .unwrap();
    agent
}

async fn retained_after_metadata() -> (
    super::connection_recovery_cases::RetainedConnectionFixture,
    Arc<super::ledger_hold_tests::ReceiverBackend>,
    Agent,
) {
    let (scope, receiver) = super::ledger_hold_tests::scoped_receiver().await;
    let fixture = super::connection_recovery_cases::RetainedConnectionFixture::from_scope(scope);
    let harness = &fixture.scope.harness;
    let ready = fixture.ready("retained-metadata").await;
    let owner = fixture
        .scope
        .coordinator
        .acquire_target(&layer2_core::agent_ownership::AgentPlacementTarget {
            agent_id: ready.id.clone(),
            sandbox_id: ready.sandbox_id.clone(),
        })
        .await
        .unwrap()
        .unwrap();
    owner
        .run(harness.updates.record_update(
            &ready.id,
            ready.conversation.runtime_generation.unwrap(),
            &mut AgentMessageAssembly::default(),
            &ConversationUpdate::Said(layer3_adapter::SessionUpdate::AvailableCommandsUpdate(
                layer3_adapter::AvailableCommandsUpdate::new(vec![
                    layer3_adapter::AvailableCommand::new("review", "Review worktree"),
                ]),
            )),
            layer2_core::now_rfc3339(),
        ))
        .await
        .unwrap()
        .unwrap();
    let updated = harness.stored(&ready.id).await;
    assert!(updated.revision > ready.revision);
    assert!(updated.conversation.last_seq > ready.conversation.last_seq);
    let logs = harness
        .store
        .agent_log(&ready.id, ready.conversation.last_seq, 10)
        .await
        .unwrap();
    assert!(matches!(
        logs[0].kind,
        AgentLogKind::AvailableCommandsSet { .. }
    ));
    // Startup already published a live stream. End that exact recording so
    // the next sweep must reattach rather than reuse a healthy connection.
    let target = Harness::target(&updated);
    let recording = harness.registry.published_attachment(&target).unwrap();
    assert!(harness.registry.target_is_attached(&target));
    assert_eq!(
        receiver.count(super::ledger_hold_tests::ReceiverEffect::Attach),
        1
    );
    harness
        .registry
        .connection_ended(recording.identity())
        .await;
    assert!(!harness.registry.target_is_attached(&target));
    assert!(harness.registry.resolve(&target).is_none());
    assert_eq!(harness.stored(&updated.id).await, updated);
    (fixture, receiver, updated)
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn runtime_capacity_retry_preserves_reopen_receipts_and_resumes_the_same_conversation() {
    use super::ledger_hold_tests::ReceiverEffect;
    use layer3_adapter::agent_sandbox::*;
    for kind in [RuntimePermitKind::Stream, RuntimePermitKind::Request] {
        let (fixture, receiver, updated) = retained_after_metadata().await;
        let harness = &fixture.scope.harness;
        let original = fixture.settled_fence(&updated.id).await;
        let target = Harness::target(&updated);
        receiver.refuse(
            ReceiverEffect::Attach,
            AdapterError::RuntimeCapacity(RuntimeCapacityFailure {
                kind,
                class: RuntimeWorkloadClass::Continuity,
                reason: RuntimeCapacityReason::Exhausted,
            }),
        );
        let result = fixture.reconcile().await;
        assert!(!matches!(result, Ok(count) if count > 0));
        assert_eq!(receiver.count(ReceiverEffect::Attach), 2);
        assert!(harness.registry.resolve(&target).is_none());
        assert_eq!(harness.stored(&updated.id).await, updated);
        assert_eq!(fixture.settled_fence(&updated.id).await, original);
        assert_eq!(fixture.reconcile().await.unwrap(), 1);
        assert_eq!(receiver.count(ReceiverEffect::Attach), 3);
        assert_eq!(harness.stored(&updated.id).await, updated);
        assert_eq!(fixture.settled_fence(&updated.id).await, original);
        assert!(harness.registry.target_is_attached(&target));
        assert_eq!(fixture.reconcile().await.unwrap(), 0);
        assert_eq!(receiver.count(ReceiverEffect::Attach), 3);
        assert_eq!(receiver.count(ReceiverEffect::Open), 1);
        fixture.scope.database.drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn reconnect_failure_after_recorded_metadata_retries_without_losing_progress() {
    use super::ledger_hold_tests::ReceiverEffect;
    let (fixture, receiver, updated) = retained_after_metadata().await;
    let harness = &fixture.scope.harness;
    let original = fixture.settled_fence(&updated.id).await;
    let target = Harness::target(&updated);
    receiver.refuse(
        ReceiverEffect::Attach,
        AdapterError::Unavailable("reconnect did not complete".into()),
    );
    let result = fixture.reconcile().await;
    assert!(!matches!(result, Ok(count) if count > 0));
    assert_eq!(receiver.count(ReceiverEffect::Attach), 2);
    assert_eq!(harness.stored(&updated.id).await, updated);
    assert!(harness.registry.resolve(&target).is_none());
    assert_eq!(fixture.settled_fence(&updated.id).await, original);
    assert_eq!(fixture.reconcile().await.unwrap(), 1);
    assert_eq!(receiver.count(ReceiverEffect::Attach), 3);
    assert_eq!(harness.stored(&updated.id).await, updated);
    assert_eq!(fixture.settled_fence(&updated.id).await, original);
    assert!(harness.registry.target_is_attached(&target));
    assert_eq!(receiver.count(ReceiverEffect::Open), 1);
    fixture.scope.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn reconnect_failure_cannot_release_expired_or_replaced_authority() {
    use layer2_core::agent_ownership::AgentPlacementTarget;
    use layer2_core::sandbox::store::AgentStopRequest;
    for replace in [false, true] {
        let (fixture, receiver, updated) = retained_after_metadata().await;
        let harness = &fixture.scope.harness;
        let placement = AgentPlacementTarget {
            agent_id: updated.id.clone(),
            sandbox_id: updated.sandbox_id.clone(),
        };
        let authority = fixture
            .scope
            .coordinator
            .acquire_target(&placement)
            .await
            .unwrap()
            .unwrap();
        assert!(harness
            .store
            .read_runtime_attachment(&authority.token, None)
            .await
            .unwrap()
            .is_some());
        let settled_fence = fixture.settled_fence(&updated.id).await;
        if replace {
            harness
                .store
                .schedule_agent_stop(AgentStopRequest {
                    target: AgentControlTarget::from(&updated),
                    reason: AgentStopReason::Owner,
                    requested_at: layer2_core::now_rfc3339(),
                })
                .await
                .unwrap();
            assert!(fixture.scope.lease(&updated.id).await.op_fence > settled_fence);
        } else {
            assert!(fixture
                .scope
                .coordinator
                .handoff(&authority, authority.revoke_transports())
                .await
                .is_ok());
        }
        let expected = fixture.scope.row(&updated.id).await;
        assert!(harness
            .store
            .read_runtime_attachment(&authority.token, None)
            .await
            .unwrap()
            .is_none());
        assert_eq!(fixture.scope.row(&updated.id).await, expected);
        assert_eq!(
            receiver.count(super::ledger_hold_tests::ReceiverEffect::Attach),
            1
        );
        fixture.scope.database.drop().await.unwrap();
    }
}

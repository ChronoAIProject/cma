use super::transaction_fence::revive_owner_fixture;
use super::*;
use crate::store::sandbox_maintenance::mongo_integration_tests::{database, fixture};
use crate::store::MongoSandboxStore;
use layer2_core::agent_ownership::{Authority, OwnershipCoordinator, ScopedCandidate};
use layer2_core::sandbox::store::{
    AgentConversationMutation, AgentConversationStore, AgentMessageCheckpoint, AgentStartupClaim,
    AgentStore, AgentWorkDiscovery, AgentWorkerStore, SandboxStoreError, StartupWorkFilter,
};
use layer2_core::sandbox::{Agent, AgentLogKind, AgentMessageAssembly, AgentUpdateOutcome};
use std::sync::Arc;

const NOW: &str = "2026-11-05T00:00:00Z";

#[path = "mongo_placement_change_tests.rs"]
mod placement_change;

async fn members(store: &MongoSandboxStore, count: usize) -> Vec<Arc<OwnershipCoordinator>> {
    let ownership = store.agent_ownership.as_ref().unwrap();
    let mut coordinators = Vec::new();
    for index in 0..count {
        coordinators.push(
            OwnershipCoordinator::register(ownership.clone(), member(&format!("member-{index}")))
                .await
                .unwrap(),
        );
    }
    coordinators
}

async fn acquire(
    store: &MongoSandboxStore,
    coordinators: &[Arc<OwnershipCoordinator>],
    agent: &Agent,
) -> Arc<Authority> {
    let preferred = preferred(store.agent_ownership.as_ref().unwrap(), &agent.id).await;
    coordinators
        .iter()
        .find(|coordinator| coordinator.instance_id == preferred)
        .unwrap()
        .acquire(&agent.id)
        .await
        .unwrap()
        .unwrap()
}

fn mutation(agent: &Agent) -> AgentConversationMutation {
    let mut next = agent.clone();
    next.revision += 1;
    next.conversation.last_seq += 1;
    next.updated_at = NOW.into();
    AgentConversationMutation {
        settings_fence: None,
        command_claim: None,
        execution_fence: None,
        trigger_execution_fence: None,
        admission_guard: None,
        expected_agent_revision: agent.revision,
        expected_last_seq: agent.conversation.last_seq,
        runtime_generation: agent.conversation.runtime_generation.unwrap(),
        agent: next,
        appended_at: NOW.into(),
        agent_logs: vec![AgentLogKind::AgentMessage {
            content: "fixture".into(),
        }],
    }
}

fn checkpoint(agent: &Agent) -> AgentMessageCheckpoint {
    AgentMessageCheckpoint {
        version: 1,
        update_id: uuid::Uuid::new_v4().to_string(),
        update_fingerprint: "a".repeat(64),
        output: None,
        native_conversation_id: agent.conversation.conversation_id.clone().unwrap(),
        runtime_generation: agent.conversation.runtime_generation.unwrap(),
        active_turn: agent.conversation.active_turn,
        after_seq: agent.conversation.last_seq,
        assembly: AgentMessageAssembly::default(),
        outcome: AgentUpdateOutcome {
            appended: vec![],
            turn_closed: false,
        },
    }
}

#[tokio::test]
#[ignore = "requires disposable Mongo replica set via CHRONO_TEST_MONGODB_URI"]
async fn actual_conversation_and_checkpoint_writes_reject_missing_and_stale_owner_epochs() {
    for count in [2, 3] {
        let (client, name, off) = database().await;
        let (_, agent) = fixture(&off, "ownership-effects").await;
        let store = off.enable_agent_ownership("member-0".into()).await.unwrap();
        let coordinators = members(&store, count).await;
        let first = acquire(&store, &coordinators, &agent).await;
        assert!(matches!(
            store.commit_agent_conversation(mutation(&agent)).await,
            Err(SandboxStoreError::Conflict)
        ));
        let initial_checkpoint = checkpoint(&agent);
        first
            .run(store.commit_agent_message_update(
                agent.clone(),
                None,
                initial_checkpoint.clone(),
                None,
            ))
            .await
            .unwrap()
            .unwrap();
        let ownership = store.agent_ownership.as_ref().unwrap();
        ownership
            .heartbeat(&first.token.instance_id, true)
            .await
            .unwrap();
        expire(ownership, &first.token).await;
        let successor = acquire(&store, &coordinators, &agent).await;
        assert!(successor.token.epoch > first.token.epoch);
        let next_checkpoint = checkpoint(&agent);
        assert_ne!(next_checkpoint.update_id, initial_checkpoint.update_id);
        let before = store.agent_message_snapshot(&agent.id).await.unwrap();
        assert!(matches!(
            first
                .run(store.commit_agent_conversation(mutation(&agent)))
                .await
                .unwrap(),
            Err(SandboxStoreError::Conflict)
        ));
        assert!(matches!(
            first
                .run(store.commit_agent_message_update(
                    agent.clone(),
                    Some(initial_checkpoint.clone()),
                    next_checkpoint.clone(),
                    None
                ))
                .await
                .unwrap(),
            Err(SandboxStoreError::Conflict)
        ));
        assert_eq!(
            store.agent_message_snapshot(&agent.id).await.unwrap(),
            before
        );
        successor
            .run(store.commit_agent_message_update(
                agent.clone(),
                Some(initial_checkpoint),
                next_checkpoint.clone(),
                None,
            ))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            store.agent_message_checkpoint(&agent.id).await.unwrap(),
            Some(next_checkpoint)
        );
        successor
            .run(store.commit_agent_conversation(mutation(&agent)))
            .await
            .unwrap()
            .unwrap();
        client.database(&name).drop().await.unwrap();
    }
}

pub(super) fn startup_scope<'a>(
    member: &'a str,
    shards: &'a [u16],
) -> layer2_core::agent_ownership::WorkScope<'a> {
    layer2_core::agent_ownership::WorkScope {
        member_instance_id: member,
        protocol: layer2_core::agent_ownership::PROTOCOL_VERSION,
        buckets: shards,
        placement_revision: 1,
    }
}

pub(super) async fn claim_startup(
    store: &MongoSandboxStore,
    scope: &layer2_core::agent_ownership::WorkScope<'_>,
) -> Option<AgentStartupClaim> {
    let now = std::time::SystemTime::now();
    let holds = Default::default();
    let filter = AgentWorkDiscovery::new(&holds, StartupWorkFilter::All);
    let page = store.due_in(scope, now, None, 10, filter).await.unwrap();
    let candidate = page.candidates.first()?;
    store
        .claim_in(scope, candidate, now, None)
        .await
        .unwrap_or_else(|error| {
            panic!(
                "startup claim failed: {} ({:?})",
                error.store_error, error.detail
            )
        })
}

#[tokio::test]
#[ignore = "requires disposable Mongo replica set via CHRONO_TEST_MONGODB_URI"]
async fn takeover_reclaims_expired_startup_under_the_same_operation_identity() {
    use crate::store::agent_admission::mongo_integration_tests::c3b_startup_fixture;

    let (client, name, off, admission, _) = c3b_startup_fixture("ownership-work").await;
    let agent = off.get_agent(&admission.agent_id).await.unwrap().unwrap();
    let shards = [layer2_core::sandbox_shard_id(agent.sandbox_id.as_str())];
    let mut predecessor = off.enable_agent_ownership("member-0".into()).await.unwrap();
    predecessor.fixture_agent_placement(&agent).await;
    let coordinators = members(&predecessor, 3).await;
    let first = acquire(&predecessor, &coordinators, &agent).await;
    predecessor.agent_manager_instance = Some(first.token.instance_id.clone());
    let original_scope = startup_scope(&first.token.instance_id, &shards);
    let original = first
        .run(claim_startup(&predecessor, &original_scope))
        .await
        .unwrap()
        .unwrap();
    assert!(first
        .run(claim_startup(&predecessor, &original_scope))
        .await
        .unwrap()
        .is_none());

    let ownership = predecessor.agent_ownership.as_ref().unwrap();
    ownership
        .heartbeat(&first.token.instance_id, true)
        .await
        .unwrap();
    expire(ownership, &first.token).await;
    let successor = acquire(&predecessor, &coordinators, &agent).await;
    assert_ne!(successor.token.instance_id, first.token.instance_id);
    assert!(successor.token.epoch > first.token.epoch);
    let mut expired = original.lease.clone();
    expired.lease_until_ms = 1;
    let advanced = predecessor
        .agents
        .update_one(
            doc! {"_id": agent.id.as_str(), "op_lease": mongodb::bson::serialize_to_document(&original.lease).unwrap()},
            doc! {"$set": {"op_lease.lease_until_ms": expired.lease_until_ms}},
        )
        .await
        .unwrap();
    assert_eq!(advanced.modified_count, 1);

    let candidate = ScopedCandidate {
        id: agent.id.clone(),
        sandbox_id: agent.sandbox_id.clone(),
        shard_id: shards[0],
        placement_revision: original_scope.placement_revision,
    };
    let before = predecessor.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(before.operation_lease(), Some(&expired));
    // Model a predecessor that still considers its local lease live. The
    // actual startup transaction must consult receiver ownership in Mongo.
    let stale_receiver = Authority::new(
        first.token.clone(),
        tokio::time::Instant::now() + std::time::Duration::from_secs(30),
    );
    let now = std::time::SystemTime::now();
    let refused = stale_receiver
        .run(predecessor.claim_in(&original_scope, &candidate, now, None))
        .await
        .expect("the claim must reach the durable receiver fence")
        .unwrap_or_else(|error| {
            panic!(
                "stale receiver custody must return a clean refusal: {} ({:?})",
                error.store_error, error.detail
            )
        });
    assert!(refused.is_none());
    assert_eq!(
        predecessor.get_agent(&agent.id).await.unwrap(),
        Some(before)
    );

    let mut store = predecessor.clone();
    store.agent_manager_instance = Some(successor.token.instance_id.clone());
    let successor_scope = startup_scope(&successor.token.instance_id, &shards);
    let next = successor
        .run(store.claim_in(&successor_scope, &candidate, now, None))
        .await
        .expect("the successor receiver must stay current during the claim")
        .unwrap_or_else(|error| {
            panic!(
                "successor startup claim failed: {} ({:?})",
                error.store_error, error.detail
            )
        })
        .expect("the successor must acquire the expired startup lease");
    assert_eq!(next.agent.id, agent.id);
    assert_eq!(next.lease.op_id, original.lease.op_id);
    assert_eq!(next.lease.op_fence, original.lease.op_fence + 1);
    assert_eq!(
        next.lease.originating_fence(),
        original.lease.originating_fence()
    );
    assert_eq!(next.lease.owner_member, successor.token.instance_id);
    assert_eq!(next.lease.deadline_at_ms, original.lease.deadline_at_ms);
    let persisted = store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(persisted.operation_lease(), Some(&next.lease));
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable Mongo replica set via CHRONO_TEST_MONGODB_URI"]
// Keep the registered Mongo gate name for the owner-fencing regression.
async fn sandbox_checkpoint_publication_fences_every_captured_remote_owner() {
    use crate::store::sandbox_mongo_integration_tests::sandbox_lifecycle_tests::active_pause_fixture;
    use layer2_core::{
        agent_ownership::{observe_transport, transport_observation_scope},
        sandbox::{
            store::{
                AgentLogStore, SandboxEventStore, SandboxLifecycleExecutionStore, SandboxStore,
            },
            SandboxEventKind,
        },
    };
    let (client, name, off) = database().await;
    let (active, agents) = active_pause_fixture(&off, "owner-reopen").await;
    let (sandbox, agents, mutation) = revive_owner_fixture(&off, active, agents).await;
    let store = off.enable_agent_ownership("member-0".into()).await.unwrap();
    let coordinators = members(&store, 3).await;
    let mut authorities = Vec::new();
    let mut logs = Vec::new();
    for agent in &agents {
        store.fixture_agent_placement(agent).await;
        authorities.push(acquire(&store, &coordinators, agent).await);
        logs.push(store.agent_log(&agent.id, 0, 20).await.unwrap());
    }
    let checkpoint_filter = doc! { "sandbox_id": sandbox.id.as_str() };
    let events = store.sandbox_events(&sandbox.id, 0, 20).await.unwrap();
    assert_eq!(
        store
            .checkpoints
            .count_documents(checkpoint_filter.clone())
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        store.commit_sandbox_lifecycle(mutation.clone()).await,
        Err(SandboxStoreError::Conflict)
    );
    let ownership = store.agent_ownership.as_ref().unwrap();
    let stale = &authorities[1];
    expire(ownership, &stale.token).await;
    let failed = transport_observation_scope(async {
        for authority in &authorities {
            observe_transport(authority.token.clone()).unwrap();
        }
        store.commit_sandbox_lifecycle(mutation.clone()).await
    })
    .await;
    assert_eq!(failed, Err(SandboxStoreError::Conflict));
    assert_eq!(
        store.get_sandbox(&sandbox.id).await.unwrap(),
        Some(sandbox.clone())
    );
    assert_eq!(
        store.sandbox_events(&sandbox.id, 0, 20).await.unwrap(),
        events
    );
    assert_eq!(
        store
            .checkpoints
            .count_documents(checkpoint_filter.clone())
            .await
            .unwrap(),
        0
    );
    for (agent, previous_log) in agents.iter().zip(&logs) {
        assert_eq!(
            store.get_agent(&agent.id).await.unwrap().as_ref(),
            Some(agent)
        );
        assert_eq!(
            &store.agent_log(&agent.id, 0, 20).await.unwrap(),
            previous_log
        );
    }

    let coordinator = coordinators
        .iter()
        .find(|coordinator| coordinator.instance_id == stale.token.instance_id)
        .unwrap();
    coordinator.handoff(stale, async { Ok(()) }).await.unwrap();
    let renewed = acquire(&store, &coordinators, &agents[1]).await;
    assert!(renewed.token.epoch > stale.token.epoch);
    authorities[1] = renewed;
    transport_observation_scope(async {
        for authority in &authorities {
            observe_transport(authority.token.clone()).unwrap();
        }
        store.commit_sandbox_lifecycle(mutation.clone()).await
    })
    .await
    .unwrap();
    assert_eq!(
        store.get_sandbox(&sandbox.id).await.unwrap(),
        Some(mutation.sandbox)
    );
    assert_eq!(
        store
            .checkpoints
            .count_documents(checkpoint_filter)
            .await
            .unwrap(),
        0
    );
    let published = store.sandbox_events(&sandbox.id, 0, 20).await.unwrap();
    assert_eq!(&published[..events.len()], events.as_slice());
    assert_eq!(
        published[events.len()..]
            .iter()
            .map(|event| &event.kind)
            .collect::<Vec<_>>(),
        mutation.events.iter().collect::<Vec<_>>()
    );
    assert_eq!(published[events.len() + 1].kind, SandboxEventKind::Revived);
    for (change, previous_log) in mutation.agents.iter().zip(&logs) {
        let agent = &change.agent;
        assert_eq!(
            store.get_agent(&agent.id).await.unwrap().as_ref(),
            Some(agent)
        );
        let published = store.agent_log(&agent.id, 0, 20).await.unwrap();
        assert_eq!(&published[..previous_log.len()], previous_log.as_slice());
        assert_eq!(
            published[previous_log.len()..]
                .iter()
                .map(|entry| &entry.kind)
                .collect::<Vec<_>>(),
            change.logs.iter().collect::<Vec<_>>()
        );
    }
    client.database(&name).drop().await.unwrap();
}

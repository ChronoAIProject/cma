use crate::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use crate::sandbox::store::{
    AgentAdmissionStore, AgentConnectionRecoveryCandidate, AgentStore, AgentWorkerStore,
    PageRequest,
};
use crate::sandbox::{Agent, AgentStatus, AgentStopReason};

use super::agent_admission_tests::{admission, created, ready_store, NOW};
use super::InMemorySandboxStore;

async fn insert_live(store: &InMemorySandboxStore, key: &str, status: AgentStatus) -> Agent {
    let creation = created(store.admit_agent(admission(key)).await.unwrap());
    let mut agent = creation.agent;
    agent.status = status;
    agent.conversation.conversation_id = Some(format!("conversation-{key}"));
    agent.conversation.runtime_generation = Some(7);
    agent.conversation.active_turn =
        matches!(status, AgentStatus::Working | AgentStatus::WaitingApproval).then_some(11);
    agent.ready_at = Some(NOW.into());
    agent.work.settle(NOW.into());
    agent.hydrate_operation_fence(12);
    agent.revision = 4;
    agent.validate_conversation().unwrap();
    store.lock().domain.agents.insert(agent.id.clone(), agent.clone());
    agent
}

#[tokio::test]
async fn live_connection_scan_is_complete_content_free_and_paginated() {
    let store = ready_store(8).await;
    let ready = insert_live(&store, "b-ready", AgentStatus::Ready).await;
    let working = insert_live(&store, "a-working", AgentStatus::Working).await;
    let paused = insert_live(&store, "c-paused", AgentStatus::Paused).await;
    let missing = created(store.admit_agent(admission("no-identity")).await.unwrap()).agent;

    let first = store
        .live_agent_connections(&PageRequest::new(2, None).unwrap())
        .await
        .unwrap();
    assert_eq!(first.items.len(), 2);
    assert!(first.next.is_some());
    let second = store
        .live_agent_connections(&PageRequest::new(2, first.next).unwrap())
        .await
        .unwrap();
    let mut ids: Vec<_> = first
        .items
        .into_iter()
        .chain(second.items)
        .map(|candidate| candidate.agent_id)
        .collect();
    ids.sort_by(|left, right| left.as_str().cmp(right.as_str()));
    let mut expected = vec![ready.id, working.id, paused.id];
    expected.sort_by(|left, right| left.as_str().cmp(right.as_str()));
    assert_eq!(ids, expected);
    assert!(!ids.contains(&missing.id));
}

#[tokio::test]
async fn recovery_observes_every_attached_live_status_without_changing_conversation_state() {
    for status in [
        AgentStatus::Ready,
        AgentStatus::Working,
        AgentStatus::WaitingApproval,
    ] {
        let store = ready_store(1).await;
        let original = insert_live(&store, status.name(), status).await;
        let page = store
            .live_agent_connections(&PageRequest::new(2, None).unwrap())
            .await
            .unwrap();

        assert_eq!(page.items.len(), 1);
        let observed = &page.items[0];
        assert!(observed.recovery_eligible);
        assert_eq!(observed.agent_id, original.id);
        assert_eq!(observed.sandbox_id, original.sandbox_id);
        assert_eq!(
            Some(observed.conversation_id.as_str()),
            original.conversation.conversation_id.as_deref()
        );
        assert_eq!(
            Some(observed.runtime_generation),
            original.conversation.runtime_generation
        );
        assert_eq!(observed.revision, original.revision);
        assert_eq!(store.get_agent(&original.id).await.unwrap(), Some(original));
    }
}

#[tokio::test]
async fn concurrent_recovery_observations_are_identical_and_leave_custody_unchanged() {
    let store = ready_store(1).await;
    let agent = insert_live(&store, "concurrent", AgentStatus::Ready).await;
    let request = PageRequest::new(1, None).unwrap();
    let (left, right) = tokio::join!(
        store.live_agent_connections(&request),
        store.live_agent_connections(&request)
    );
    let left = left.unwrap();
    let right = right.unwrap();

    assert_eq!(left.items.len(), 1);
    assert_eq!(left.items, right.items);
    assert!(left.items[0].recovery_eligible);
    assert_eq!(store.get_agent(&agent.id).await.unwrap(), Some(agent));
}

#[tokio::test]
async fn replacement_conversation_is_discovered_with_its_own_generation_and_revision() {
    let store = ready_store(1).await;
    let original = insert_live(&store, "stale", AgentStatus::Working).await;
    let request = PageRequest::new(1, None).unwrap();
    let old = store.live_agent_connections(&request).await.unwrap();
    let mut replacement = original.clone();
    replacement.conversation.conversation_id = Some("replacement-conversation".into());
    replacement.conversation.runtime_generation = Some(8);
    replacement.revision += 1;
    replacement.hydrate_operation_fence(13);
    store
        .lock()
        .domain
        .agents
        .insert(replacement.id.clone(), replacement.clone());
    let current = store.live_agent_connections(&request).await.unwrap();

    assert_eq!(old.items[0].runtime_generation, 7);
    assert_eq!(old.items[0].revision, original.revision);
    assert_eq!(current.items[0].agent_id, original.id);
    assert_eq!(current.items[0].conversation_id, "replacement-conversation");
    assert_eq!(current.items[0].runtime_generation, 8);
    assert_eq!(current.items[0].revision, replacement.revision);
    assert_ne!(current.items, old.items);
    assert_eq!(
        store.get_agent(&original.id).await.unwrap(),
        Some(replacement)
    );
}

#[tokio::test]
async fn recovery_needs_a_retained_conversation_and_positive_runtime_generation() {
    let store = ready_store(1).await;
    let agent = insert_live(&store, "attachment", AgentStatus::Ready).await;

    for (conversation, generation) in [
        (None, Some(7)),
        (Some(""), Some(7)),
        (Some("valid"), None),
        (Some("valid"), Some(0)),
    ] {
        let mut incomplete = agent.clone();
        incomplete.conversation.conversation_id = conversation.map(str::to_owned);
        incomplete.conversation.runtime_generation = generation;
        assert!(AgentConnectionRecoveryCandidate::from_agent(&incomplete).is_none());
    }
    assert!(AgentConnectionRecoveryCandidate::from_agent(&agent).is_some());
    assert_eq!(store.get_agent(&agent.id).await.unwrap(), Some(agent));
}

#[tokio::test]
async fn stop_intent_paused_state_and_startup_custody_are_ineligible_for_recovery() {
    let store = ready_store(3).await;
    let mut stopping = insert_live(&store, "stopping", AgentStatus::Ready).await;
    stopping.status = AgentStatus::Stopping;
    stopping.requested_stop_reason = Some(AgentStopReason::Owner);
    stopping.hydrate_operation_lease(Some(
        ActiveOpLease::successor(
            None,
            "stop".into(),
            MajorOpKind::StopAgent,
            "worker".into(),
            0,
        )
        .unwrap(),
    ));
    store
        .lock()
        .domain
        .agents
        .insert(stopping.id.clone(), stopping.clone());

    let paused = insert_live(&store, "paused", AgentStatus::Paused).await;
    let mut starting = insert_live(&store, "starting", AgentStatus::Ready).await;
    starting.status = AgentStatus::Starting;
    starting.hydrate_operation_lease(Some(
        ActiveOpLease::successor(
            None,
            "start".into(),
            MajorOpKind::StartAgent,
            "worker".into(),
            0,
        )
        .unwrap(),
    ));
    store
        .lock()
        .domain
        .agents
        .insert(starting.id.clone(), starting.clone());

    let candidates = store
        .live_agent_connections(&PageRequest::new(3, None).unwrap())
        .await
        .unwrap();
    for original in [stopping, paused, starting] {
        assert!(!candidates
            .items
            .iter()
            .any(|candidate| { candidate.agent_id == original.id && candidate.recovery_eligible }));
        assert_eq!(store.get_agent(&original.id).await.unwrap(), Some(original));
    }
}

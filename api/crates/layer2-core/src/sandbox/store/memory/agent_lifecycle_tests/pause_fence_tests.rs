use super::*;
use crate::sandbox::store::{
    AgentStartupPublication, SandboxLifecycleCommand, SandboxLifecycleCommandDisposition,
    SandboxLifecycleCommandResult, SandboxLifecycleCommandStore, SandboxStore,
};
use crate::sandbox::{Sandbox, SandboxStatus};
use std::time::SystemTime;

async fn pause(store: &super::super::InMemorySandboxStore, sandbox: &Sandbox, at: &str) -> Sandbox {
    let result = store
        .schedule_sandbox_lifecycle(SandboxLifecycleCommand::pause(
            sandbox.id.clone(),
            sandbox.owner.clone(),
            at.to_owned(),
            None,
        ))
        .await
        .unwrap();
    let SandboxLifecycleCommandResult::Accepted(outcome) = result else {
        panic!("the active parent must admit manual Pause");
    };
    assert_eq!(
        outcome.disposition,
        SandboxLifecycleCommandDisposition::Scheduled
    );
    assert_eq!(outcome.sandbox.status, SandboxStatus::Pausing);
    outcome.sandbox
}

#[tokio::test]
async fn memory_pause_first_fences_the_startup_claim_and_ready_publication() {
    let store = lifecycle_store(2).await;
    let first = created(
        store
            .admit_agent(admission("pause-in-flight"))
            .await
            .unwrap(),
    );
    let sibling = created(
        store
            .admit_agent(admission("pause-unclaimed"))
            .await
            .unwrap(),
    );
    let now = SystemTime::now();
    let at = crate::rfc3339_at(now);
    let claim = claim_startup(&store, &first.agent, "worker", now)
        .await
        .unwrap();
    let proof = super::super::startup_commands::fixture_startup_proof(&store, &claim);
    let pausing = pause(&store, &claim.sandbox, &at).await;
    let before_events = store.sandbox_events(&pausing.id, 0, 20).await.unwrap();
    let before_log = store.agent_log(&first.agent.id, 0, 10).await.unwrap();
    let sibling_lease = store.startup_lease_for_test(&sibling.agent.id);

    assert!(claim_startup(&store, &sibling.agent, "worker", now)
        .await
        .is_none());
    assert!(store.startup_custody(&claim, None).await.unwrap().is_none());
    assert_eq!(
        store
            .publish_startup_ready(&claim, &proof, &at)
            .await
            .unwrap(),
        AgentStartupPublication::Superseded
    );
    assert_eq!(
        store.startup_lease_for_test(&first.agent.id),
        Some(claim.lease.clone())
    );
    assert_eq!(
        store.startup_lease_for_test(&sibling.agent.id),
        sibling_lease
    );
    assert_eq!(
        store.get_sandbox(&pausing.id).await.unwrap(),
        Some(pausing.clone())
    );
    assert_eq!(
        store.get_agent(&first.agent.id).await.unwrap(),
        Some(claim.agent)
    );
    assert_eq!(
        store.get_worktree(&claim.worktree.id).await.unwrap(),
        Some(claim.worktree)
    );
    assert_eq!(
        store.agent_log(&first.agent.id, 0, 10).await.unwrap(),
        before_log
    );
    assert_eq!(
        store.sandbox_events(&pausing.id, 0, 20).await.unwrap(),
        before_events
    );
}

#[tokio::test]
async fn memory_startup_publication_precedes_pause_without_a_second_ready_event() {
    let store = lifecycle_store(1).await;
    let first = created(
        store
            .admit_agent(admission("ready-before-pause"))
            .await
            .unwrap(),
    );
    let now = SystemTime::now();
    let at = crate::rfc3339_at(now);
    let claim = claim_startup(&store, &first.agent, "worker", now)
        .await
        .unwrap();
    let proof = super::super::startup_commands::fixture_startup_proof(&store, &claim);
    assert_eq!(
        store
            .publish_startup_ready(&claim, &proof, &at)
            .await
            .unwrap(),
        AgentStartupPublication::Committed
    );
    assert_eq!(
        store
            .publish_startup_ready(&claim, &proof, &at)
            .await
            .unwrap(),
        AgentStartupPublication::Replayed
    );
    let ready = store.get_agent(&first.agent.id).await.unwrap().unwrap();
    assert_eq!(ready.status, AgentStatus::Ready);
    assert_eq!(
        ready.conversation.runtime_generation,
        Some(proof.runtime_generation)
    );
    let pausing = pause(&store, &claim.sandbox, &at).await;
    let before_log = store.agent_log(&first.agent.id, 0, 10).await.unwrap();
    let before_events = store.sandbox_events(&pausing.id, 0, 20).await.unwrap();

    assert_eq!(
        store
            .publish_startup_ready(&claim, &proof, &at)
            .await
            .unwrap(),
        AgentStartupPublication::Unresolved
    );
    assert_eq!(
        store.agent_log(&first.agent.id, 0, 10).await.unwrap(),
        before_log
    );
    assert_eq!(
        store.sandbox_events(&pausing.id, 0, 20).await.unwrap(),
        before_events
    );
    assert_eq!(
        before_events.iter().filter(|event| matches!(
            &event.kind,
            SandboxEventKind::AgentStatusChanged { agent_id, from: AgentStatus::Starting, to: AgentStatus::Ready }
                if agent_id == &first.agent.id
        )).count(),
        1
    );
}

#[tokio::test]
async fn memory_startup_ready_requires_the_original_active_parent_generation() {
    let store = lifecycle_store(2).await;
    let first = created(
        store
            .admit_agent(admission("changed-parent-generation"))
            .await
            .unwrap(),
    );
    let now = SystemTime::now();
    let at = crate::rfc3339_at(now);
    let claim = claim_startup(&store, &first.agent, "worker", now)
        .await
        .unwrap();
    let proof = super::super::startup_commands::fixture_startup_proof(&store, &claim);
    let mut replacement = claim.sandbox.clone();
    replacement.revision += 1;
    replacement.lifecycle.runtime_generation_high_water = 2;
    let runtime = replacement.runtime.as_mut().unwrap();
    runtime.runtime_id = "fixture-replacement-runtime".into();
    runtime.provision_generation = Some(2);
    runtime.boot_id = Some("b".repeat(32));
    replacement.validate().unwrap();
    store
        .save_sandbox(claim.sandbox.revision, replacement.clone())
        .await
        .unwrap();

    let before_events = store.sandbox_events(&replacement.id, 0, 20).await.unwrap();
    let before_log = store.agent_log(&first.agent.id, 0, 10).await.unwrap();
    assert!(store.startup_custody(&claim, None).await.unwrap().is_none());
    assert_eq!(
        store
            .publish_startup_ready(&claim, &proof, &at)
            .await
            .unwrap(),
        AgentStartupPublication::Superseded
    );
    assert_eq!(
        store.agent_log(&first.agent.id, 0, 10).await.unwrap(),
        before_log
    );
    assert_eq!(
        store.sandbox_events(&replacement.id, 0, 20).await.unwrap(),
        before_events
    );
    assert_eq!(
        store.get_agent(&first.agent.id).await.unwrap(),
        Some(claim.agent)
    );
    assert_eq!(
        store.get_sandbox(&replacement.id).await.unwrap(),
        Some(replacement.clone())
    );
    let second = created(
        store
            .admit_agent(admission("replacement-generation-startup"))
            .await
            .unwrap(),
    );
    let fresh = claim_startup(&store, &second.agent, "worker", SystemTime::now())
        .await
        .unwrap();
    assert_eq!(fresh.sandbox.runtime, replacement.runtime);
    assert_eq!(fresh.sandbox.lifecycle.runtime_generation_high_water, 2);
}

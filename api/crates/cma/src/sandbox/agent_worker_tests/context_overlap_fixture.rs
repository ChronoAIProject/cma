//! Real parent records for the context orchestration contract.
use super::*;

pub(crate) async fn parents() -> (Agent, Sandbox, Workspace, layer2_core::sandbox::Worktree) {
    let harness = Harness::new(Arc::new(EmptyAgentSkillResolver)).await;
    let agent = harness.admit("context-overlap", vec![]).await;
    let sandbox = harness
        .store
        .get_sandbox(&agent.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let workspace = harness
        .store
        .get_workspace(&agent.workspace_id)
        .await
        .unwrap()
        .unwrap();
    let worktree = harness
        .store
        .get_worktree(&agent.worktree_id)
        .await
        .unwrap()
        .unwrap();
    (agent, sandbox, workspace, worktree)
}

pub(in crate::sandbox) async fn unbound_worker() -> (Arc<AgentWorker>, Agent) {
    let harness = Harness::new(Arc::new(EmptyAgentSkillResolver)).await;
    let agent = harness.admit("inspection-correlation", vec![]).await;
    let mut sandbox = harness
        .store
        .get_sandbox(&agent.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let expected = sandbox.revision;
    sandbox.runtime = None;
    sandbox.revision += 1;
    harness.store.save_sandbox(expected, sandbox).await.unwrap();
    (harness.worker, agent)
}

/// Run the real inspection path against an intentionally absent runtime.
pub(crate) async fn missing_runtime() -> (Arc<AgentWorker>, Agent) {
    let harness = Harness::new(Arc::new(EmptyAgentSkillResolver)).await;
    let agent = harness.admit("inspection-diagnostics", vec![]).await;
    harness.adapter.teardown(&harness.runtime).await.unwrap();
    (harness.worker, agent)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum StartupPrompt {
    None,
    Api,
    Trigger,
    Onboarding,
}

pub(super) async fn admit_rollback_agent(
    fixture: &super::first_message_contention_tests::scoped_startup::Fixture,
    client: &mongodb::Client,
    prompt: StartupPrompt,
) -> Agent {
    use layer2_core::profiles::content_digest;
    use layer2_core::resource_access::ResourceActor;

    const TEXT: &str = "Inspect the prepared workspace";
    let harness = &fixture.harness;
    let owner = harness.workspace.owner.clone();
    let mut profile = super::fixture_models::agent_profile(Vec::new());
    profile.digest = content_digest(&profile.content).unwrap();
    let mut request = AgentAdmission {
        binding: None,
        created_by: None,
        owner: owner.clone(),
        workspace_id: harness.workspace.id.clone(),
        agent_id: AgentId::generate(),
        worktree_id: WorktreeId::generate(),
        profile,
        capabilities: RuntimeCapabilities::new([RuntimeCapability::Conversation]),
        title: None,
        first_message: None,
        origin: AgentOrigin::Manual,
        creation_key: "rollback-original".into(),
        event_at: rfc3339_at(SystemTime::now()),
    };
    if prompt == StartupPrompt::Onboarding {
        request.origin = AgentOrigin::Lifecycle {
            operation_id: "rollback-onboarding".into(),
        };
        request.creation_key = format!("lifecycle:{}", content_digest(&request.origin).unwrap());
        request.created_by = Some(ResourceActor::Human {
            subject: owner.clone(),
        });
    } else if prompt == StartupPrompt::Trigger {
        request.origin = AgentOrigin::Trigger {
            trigger_id: "trg_rollback_seed".into(),
            launch_id: "lch_rollback_seed".into(),
        };
        request.creation_key = format!(
            "trigger-profile:{}",
            content_digest(&request.origin).unwrap()
        );
    }
    if matches!(prompt, StartupPrompt::Api | StartupPrompt::Onboarding) {
        request.first_message =
            Some(FirstMessageRecord::new(&request.creation_key, TEXT, &request.event_at).unwrap());
    }
    let admitted = harness
        .store
        .admit_agent(request.clone())
        .await
        .unwrap()
        .creation()
        .agent
        .clone();
    if prompt != StartupPrompt::Trigger {
        return admitted;
    }
    let launch = super::startup_cases::retained_launch_for_first_prompt(
        client.clone(),
        fixture.database.name(),
        harness,
        &admitted,
        TEXT,
    )
    .await;
    request.origin = AgentOrigin::Trigger {
        trigger_id: launch.trigger_id.to_string(),
        launch_id: launch.id.to_string(),
    };
    request.creation_key = format!("trigger:{}", content_digest(&request.origin).unwrap());
    request.created_by = Some(ResourceActor::Trigger {
        subject: owner,
        launch_id: launch.id,
    });
    request.event_at = rfc3339_at(SystemTime::now());
    request.first_message =
        Some(FirstMessageRecord::new(&request.creation_key, TEXT, &request.event_at).unwrap());
    let reused = harness
        .store
        .admit_agent_reusing_profile(request)
        .await
        .unwrap();
    assert!(matches!(&reused, AgentAdmissionResult::Existing(_)));
    assert_eq!(reused.creation().agent.id, admitted.id);
    reused.creation().agent.clone()
}

use layer2_core::resource_access::{ResourceActor, ResourceOwner, ResourcePolicyFence};
use layer2_core::sandbox::agent_io::TriggerFirstMessageBinding;
use layer2_core::sandbox::store::AgentAdmission;
use layer2_core::sandbox::{
    AgentOrigin, AgentStatus, FirstMessageDelivery, FirstMessageFailure, SandboxOrigin,
    SandboxStatus, WorkspaceOrigin, WorkspaceStatus,
};
use layer2_core::trigger_domain::{
    Launch, LaunchAuthorityClass, LaunchEffectKind, LaunchState, LaunchStepKey, LaunchStepStatus,
    LaunchWorkStep,
};
use layer2_core::{AgentId, SandboxId, WorkspaceId};

use super::super::worker::LaunchResourceDriver;
use super::fixtures_tests::{
    agent_resource, frozen_inputs, reused_resolution, sandbox_resource, stamp, time,
    workspace_resource, Harness,
};

fn existing_harness() -> Harness {
    let sandbox_id = SandboxId("sbx_existing".into());
    let workspace_id = WorkspaceId("wks_existing".into());
    let agent_id = AgentId("agt_existing".into());
    let harness = Harness::new(
        LaunchAuthorityClass::Visitor,
        reused_resolution(
            sandbox_id.clone(),
            Some(workspace_id.clone()),
            Some(agent_id.clone()),
        ),
        Vec::new(),
        false,
    );
    let mut launch = harness.launch();
    launch.first_message = FirstMessageDelivery::Completed;
    let step = launch
        .steps
        .iter_mut()
        .find(|step| step.key == LaunchStepKey::FirstMessage)
        .unwrap();
    step.status = LaunchStepStatus::Completed;
    step.started_at = Some(stamp(0));
    step.completed_at = Some(stamp(0));
    harness.store.insert(launch.clone());
    let previous = frozen_inputs(
        harness.inputs.trigger_id.clone(),
        "previous",
        3,
        "Original request",
        true,
    );
    harness.driver.install_context(previous.clone());
    harness.driver.put_sandbox(sandbox_resource(
        &previous.profiles,
        launch.owner.clone(),
        sandbox_id.clone(),
        SandboxStatus::Paused,
        SandboxOrigin::Manual,
    ));
    harness.driver.put_workspace(workspace_resource(
        &previous.profiles,
        launch.owner.clone(),
        sandbox_id.clone(),
        workspace_id.clone(),
        WorkspaceStatus::Ready,
        WorkspaceOrigin::SandboxProfile { index: 0 },
    ));
    harness.driver.put_agent(agent_resource(
        &previous.profiles,
        launch.owner,
        sandbox_id,
        workspace_id,
        agent_id.clone(),
        AgentStatus::Paused,
        AgentOrigin::Trigger {
            trigger_id: launch.trigger_id.to_string(),
            launch_id: "lch_previous".into(),
        },
        Some("Original request".into()),
    ));
    harness.driver.complete_first_message(&agent_id, 0);
    harness
}

#[tokio::test]
async fn repeat_with_identical_prompt_does_not_observe_an_earlier_launch_failure() {
    let harness = late_reuse_harness();
    let agent_id = harness.launch().resolution.agent.id().unwrap().clone();
    let before = harness.driver.agent_value(&agent_id);
    harness.worker.run_due(time(1)).await.unwrap();
    let repeated = harness.launch();
    assert_eq!(repeated.state, LaunchState::Ready, "{:?}", repeated.failure);
    assert!(repeated.first_message_evidence.is_none());
    assert_eq!(
        harness.driver.agent_value(&agent_id).conversation,
        before.conversation
    );
    assert!(harness.driver.calls().is_empty());
}

#[tokio::test]
async fn repeat_recovers_unobserved_delivery_after_lease_expiry() {
    let harness = late_reuse_harness();
    for minute in 1..=5 {
        harness.run(minute).await;
    }
    let mut launch = harness.launch();
    let agent_id = launch.resolution.agent.id().unwrap().clone();
    let agent = harness.driver.agent_value(&agent_id);
    let record = agent.conversation.first_message.as_ref().unwrap();
    // A worker running the old implementation already accepted the earlier
    // launch's same-text record and claimed delivery before failing validation.
    let fence = launch
        .work
        .claim("previous".into(), &stamp(6), stamp(7))
        .unwrap();
    launch
        .record_worker_agent_ready("previous", fence, &agent_id, Some(record), stamp(6))
        .unwrap();
    assert_eq!(launch.state, LaunchState::MessagePending);
    assert_eq!(launch.work.step, LaunchWorkStep::DeliverFirstMessage);
    let fence = launch
        .work
        .claim("previous".into(), &stamp(7), stamp(8))
        .unwrap();
    let claimed = launch.clone();
    assert!(launch
        .record_worker_first_message("previous", fence, &agent_id, record, stamp(8), stamp(7))
        .is_err());
    assert_eq!(launch, claimed);
    assert!(launch
        .record_worker_existing_conversation_ready("stale", fence, &agent_id, stamp(7))
        .is_err());
    assert_eq!(launch, claimed);
    harness.store.insert(launch);
    assert_eq!(harness.worker.run_due(time(7)).await.unwrap(), 0);
    assert_eq!(harness.worker.run_due(time(9)).await.unwrap(), 1);
    let recovered = harness.launch();
    assert_eq!(recovered.state, LaunchState::Ready);
    assert_eq!(recovered.first_message, FirstMessageDelivery::Completed);
    assert!(recovered.first_message_evidence.is_none());
    assert!(recovered.failure.is_none());
    harness.worker.run_due(time(10)).await.unwrap();
    assert_eq!(harness.launch().event_head, recovered.event_head);
    assert_eq!(
        harness.driver.agent_value(&agent_id).conversation,
        agent.conversation
    );
    assert!(harness.driver.calls().is_empty());
}

#[tokio::test]
async fn prepared_agent_reuse_still_reports_the_current_launch_failure() {
    let harness = late_reuse_harness();
    let launch = harness.launch();
    install_prepared_agent_failure(&harness, &launch, false);
    harness.worker.run_due(time(2)).await.unwrap();
    let failed = harness.launch();
    assert_eq!(failed.state, LaunchState::FailedTerminal);
    assert_eq!(failed.first_message, FirstMessageDelivery::Failed);
    assert_eq!(failed.failure.unwrap().code, "first_message_failed");
    assert!(failed.first_message_evidence.is_some());
    assert!(harness.driver.calls().is_empty());
}

#[tokio::test]
async fn prepared_agent_reuse_preserves_the_first_message_bound_to_an_earlier_launch() {
    let harness = late_reuse_harness();
    let mut prior = harness.launch();
    prior.id = layer2_core::LaunchId::generate();
    install_prepared_agent_failure(&harness, &prior, true);
    harness.worker.run_due(time(2)).await.unwrap();
    let repeated = harness.launch();
    assert_eq!(repeated.state, LaunchState::Ready);
    assert!(repeated.first_message_evidence.is_none());
    assert!(repeated.failure.is_none());
    assert!(harness.driver.calls().is_empty());
}

#[tokio::test]
async fn reused_agent_cannot_replace_the_current_command_with_another_launch_record() {
    let harness = late_reuse_harness();
    let mut launch = harness.launch();
    install_prepared_agent_failure(&harness, &launch, false);
    launch.id = layer2_core::LaunchId::generate();
    install_prepared_agent_failure(&harness, &launch, false);
    harness.worker.run_due(time(2)).await.unwrap();
    let failed = harness.launch();
    assert_eq!(failed.state, LaunchState::FailedTerminal);
    assert_eq!(failed.failure.unwrap().code, "launch_first_message_invalid");
    assert!(failed.first_message_evidence.is_none());
    assert!(harness.driver.calls().is_empty());
}

#[tokio::test]
async fn legacy_launch_reports_verified_refusal_before_dispatch_without_a_send_cursor() {
    let harness = late_reuse_harness();
    let launch = harness.launch();
    install_prepared_agent_failure(&harness, &launch, true);
    harness.worker.run_due(time(2)).await.unwrap();
    let failed = harness.launch();
    assert_eq!(failed.state, LaunchState::FailedTerminal);
    assert_eq!(
        failed.failure.as_ref().unwrap().code,
        "first_message_failed"
    );
    assert!(failed.first_message_evidence.is_none());
    assert!(failed
        .steps
        .iter()
        .any(|step| step.key == LaunchStepKey::FirstMessage
            && step.status == LaunchStepStatus::Failed));
    assert!(harness.driver.calls().is_empty());
}

fn install_prepared_agent_failure(harness: &Harness, launch: &Launch, before_dispatch: bool) {
    let agent_id = launch.resolution.agent.id().unwrap().clone();
    let mut agent = agent_resource(
        &harness.inputs.profiles,
        launch.owner.clone(),
        launch.resolution.sandbox.id().unwrap().clone(),
        launch.resolution.workspace.id().unwrap().clone(),
        agent_id,
        AgentStatus::Ready,
        AgentOrigin::WorkspaceProfile { index: 0 },
        Some(harness.inputs.revision.content.first_message.clone()),
    );
    agent.creation_key = format!("workspace-profile:{}:0", agent.workspace_id);
    agent
        .conversation
        .first_message
        .as_mut()
        .unwrap()
        .origin_key = agent.creation_key.clone();
    let parent = harness.driver.sandbox_value(&agent.sandbox_id);
    let origin = AgentOrigin::Trigger {
        trigger_id: launch.trigger_id.to_string(),
        launch_id: launch.id.to_string(),
    };
    let admission = AgentAdmission {
        binding: None,
        created_by: Some(ResourceActor::Trigger {
            subject: launch.owner.clone(),
            launch_id: launch.id.clone(),
        }),
        owner: launch.owner.clone(),
        workspace_id: agent.workspace_id.clone(),
        agent_id: agent.id.clone(),
        worktree_id: agent.worktree_id.clone(),
        profile: agent.profile.clone(),
        capabilities: agent.capabilities.clone(),
        title: None,
        first_message: agent.conversation.first_message.clone(),
        creation_key: format!(
            "trigger:{}",
            layer2_core::profiles::content_digest(&origin).unwrap()
        ),
        origin,
        event_at: stamp(0),
    };
    let (binding, _) = TriggerFirstMessageBinding::prepare(
        launch,
        &admission,
        &agent,
        &parent,
        ResourcePolicyFence {
            sandbox_id: parent.id.clone(),
            sandbox_created_at: parent.created_at.clone(),
            policy_revision: 1,
        },
        ResourceOwner::Person {
            subject: launch.owner.clone(),
        },
        (
            layer2_core::ids::AgentCommandId::generate(),
            layer2_core::ids::AgentResponseId::generate(),
        ),
    )
    .unwrap();
    if launch.id == harness.launch_id {
        let receipt = binding.receipt();
        let mut current = harness.launch();
        current.first_message_command =
            Some(layer2_core::trigger_domain::LaunchFirstMessageCommand {
                agent_id: agent.id.clone(),
                command_id: receipt.envelope.command_id.clone(),
                response_id: receipt.response_id.clone().unwrap(),
            });
        harness.store.insert(current);
    }
    let message = agent.conversation.first_message.as_mut().unwrap();
    message.common_binding = Some(binding);
    if before_dispatch {
        message.fail_common_before_dispatch(stamp(1)).unwrap();
    } else {
        message.fence_dispatch(1, 1, stamp(1)).unwrap();
        message
            .fail(
                FirstMessageFailure::new(
                    "current_failure",
                    "Current delivery failed",
                    false,
                    stamp(1),
                )
                .unwrap(),
            )
            .unwrap();
    }
    harness.driver.put_agent(agent);
}

fn late_reuse_harness() -> Harness {
    let sandbox_id = SandboxId("sbx_repeat".into());
    let workspace_id = WorkspaceId("wks_repeat".into());
    let agent_id = AgentId("agt_repeat".into());
    let harness = Harness::new(
        LaunchAuthorityClass::Visitor,
        reused_resolution(
            sandbox_id.clone(),
            Some(workspace_id.clone()),
            Some(agent_id.clone()),
        ),
        Vec::new(),
        true,
    );
    let launch = harness.launch();
    let profiles = &harness.inputs.profiles;
    harness.driver.put_sandbox(sandbox_resource(
        profiles,
        launch.owner.clone(),
        sandbox_id.clone(),
        SandboxStatus::Active,
        SandboxOrigin::Manual,
    ));
    harness.driver.put_workspace(workspace_resource(
        profiles,
        launch.owner.clone(),
        sandbox_id.clone(),
        workspace_id.clone(),
        WorkspaceStatus::Ready,
        WorkspaceOrigin::SandboxProfile { index: 0 },
    ));
    let mut agent = agent_resource(
        profiles,
        launch.owner,
        sandbox_id,
        workspace_id,
        agent_id,
        AgentStatus::Ready,
        AgentOrigin::Trigger {
            trigger_id: launch.trigger_id.to_string(),
            launch_id: "lch_previous".into(),
        },
        Some(harness.inputs.revision.content.first_message.clone()),
    );
    let earlier = layer2_core::rfc3339_at(time(0) - std::time::Duration::from_secs(60));
    agent.created_at = earlier.clone();
    agent.ready_at = Some(earlier.clone());
    let message = agent.conversation.first_message.as_mut().unwrap();
    message.queued_at = earlier.clone();
    message.fence_dispatch(1, 1, earlier.clone()).unwrap();
    message
        .fail(
            FirstMessageFailure::new("prior_failure", "Earlier delivery failed", false, earlier)
                .unwrap(),
        )
        .unwrap();
    agent.validate_conversation().unwrap();
    harness.driver.put_agent(agent);
    harness
}

#[tokio::test]
async fn existing_conversation_revives_original_parents_without_resending_after_republish() {
    let harness = existing_harness();
    let original = harness.launch();
    let sandbox_id = original.resolution.sandbox.id().unwrap();
    let agent_id = original.resolution.agent.id().unwrap();
    let before = harness.driver.agent_value(agent_id);
    harness.run(1).await;
    assert_eq!(harness.launch().state, LaunchState::SandboxPending);
    assert!(harness.launch().ready_at.is_none());
    assert_eq!(
        harness.driver.sandbox_value(sandbox_id).status,
        SandboxStatus::Reviving
    );
    harness.run(2).await;
    assert!(harness.launch().blocked_reason.is_some());
    harness
        .driver
        .mutate_sandbox(sandbox_id, |sandbox| sandbox.status = SandboxStatus::Active);
    harness
        .driver
        .mutate_agent(agent_id, |agent| agent.status = AgentStatus::Ready);
    for minute in 3..=7 {
        harness.run(minute).await;
    }
    let ready = harness.launch();
    assert_eq!(ready.state, LaunchState::Ready);
    assert_eq!(ready.resolution, original.resolution);
    assert_eq!(harness.driver.resource_counts(), (1, 1, 1));
    let calls = harness.driver.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].kind, LaunchEffectKind::ReviveSandbox);
    let after = harness.driver.agent_value(agent_id);
    assert_eq!(after.conversation, before.conversation);
    assert_eq!(after.worktree_id, before.worktree_id);
    assert_eq!(after.profile, before.profile);
    assert!(harness
        .driver
        .profile_queries()
        .iter()
        .all(|target| target.agent_profile.id == before.profile.id));
}

#[tokio::test]
async fn existing_conversation_foreign_parent_is_refused_before_revival() {
    let harness = existing_harness();
    let workspace_id = harness.launch().resolution.workspace.id().unwrap().clone();
    let mut workspace = harness
        .driver
        .workspace(&workspace_id)
        .await
        .unwrap()
        .unwrap();
    workspace.owner = layer2_core::SubjectId::new("another-owner");
    harness.driver.put_workspace(workspace);
    harness.run(1).await;
    let refused = harness.launch();
    assert_eq!(refused.state, LaunchState::FailedTerminal);
    assert_eq!(
        refused.failure.unwrap().code,
        "launch_existing_conversation_invalid"
    );
    assert!(harness.driver.calls().is_empty());
}

#[tokio::test]
async fn existing_conversation_requires_original_agent_and_frozen_workspace_digest() {
    for foreign_agent in [false, true] {
        let harness = existing_harness();
        let launch = harness.launch();
        if foreign_agent {
            let agent_id = launch.resolution.agent.id().unwrap();
            harness.driver.mutate_agent(agent_id, |agent| {
                agent.id = AgentId("agt_foreign_existing".into());
            });
        } else {
            let workspace_id = launch.resolution.workspace.id().unwrap();
            let mut workspace = harness
                .driver
                .workspace(workspace_id)
                .await
                .unwrap()
                .unwrap();
            workspace
                .profile
                .content
                .setup_commands
                .push("unreviewed".into());
            harness.driver.put_workspace(workspace);
        }

        harness.run(1).await;

        let refused = harness.launch();
        assert_eq!(refused.state, LaunchState::FailedTerminal);
        assert_eq!(
            refused.failure.unwrap().code,
            "launch_existing_conversation_invalid"
        );
        assert_eq!(refused.resolution, launch.resolution);
        assert!(harness.driver.profile_queries().is_empty());
        assert!(harness.driver.calls().is_empty());
    }
}

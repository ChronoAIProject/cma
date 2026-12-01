use super::*;
use layer3_adapter::{
    codex::{render_open_agent_plan, CodexConfig},
    wire::v4::{MutationProvenance, OpenAgentCompleteRequest, WorktreeTarget},
    AgentHomeRequest,
};

#[tokio::test]
async fn prepared_native_session_reaches_ready_through_owned_home_intent() {
    let skills = ScriptedSkills::new([Ok(vec![])]);
    let harness = Harness::with_upgrade_support(skills.clone()).await;
    let admitted = harness.admit("prepared-handoff", vec![]).await;
    let mut agent = harness.stored(&admitted.id).await;
    let sandbox = harness
        .store
        .get_sandbox(&agent.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let worktree = harness
        .store
        .get_worktree(&agent.worktree_id)
        .await
        .unwrap()
        .unwrap();
    let fence = agent.work.next_fence;
    let key =
        layer2_core::DeterministicKeyTree::new(agent.id.as_str(), "fixture-warm-handoff", fence)
            .supervisor_operation_key("open_agent_complete");
    let home = AgentHomeRequest::new(
        key.as_str(),
        crate::sandbox::runtime_mapping::runtime_options(&agent, &sandbox, &worktree),
        agent.profile.content.system_prompt.clone(),
        vec![],
    );
    let payload = render_open_agent_plan(
        &home,
        WorktreeTarget {
            workspace: harness.workspace.name.clone(),
            name: worktree.name.clone(),
        },
        worktree.base_commit,
        &CodexConfig::default(),
    )
    .unwrap();
    let runtime = harness
        .adapter
        .runtime_status(&harness.runtime)
        .await
        .unwrap()
        .ready_process_identity()
        .unwrap();
    harness.backend.record_receiver_observations();
    let opened = harness
        .adapter
        .open_agent_complete(
            &harness.runtime,
            &OpenAgentCompleteRequest::new_v4(
                fence,
                payload,
                MutationProvenance {
                    originating_fence: fence,
                    runtime,
                    workspace_id: Some(harness.workspace.id.to_string()),
                },
            ),
        )
        .await
        .unwrap();
    assert_eq!(opened.authority_fence, fence);
    assert_eq!(opened.receipt.rt_op_id, key.as_str());
    let conversation = opened.receipt.conversation_id.to_string();
    let revision = agent.revision;
    agent.work.warm_conversation_id = Some(conversation.clone());
    agent.work.resolved_skills = Some(vec![]);
    agent.work.step = AgentWorkStep::OpenConversation;
    agent.work.next_fence += 1;
    agent.revision += 1;
    skills.locators.lock().unwrap().push_back(vec![]);
    harness
        .store
        .save_agent(revision, agent.clone())
        .await
        .unwrap();

    assert!(harness
        .worker
        .run_scheduled(&agent.id, harness.now)
        .await
        .unwrap());
    let ready = harness.stored(&agent.id).await;
    assert_eq!(ready.status, AgentStatus::Ready);
    assert_eq!(ready.work.step, AgentWorkStep::None);
    assert_eq!(ready.conversation.conversation_id, Some(conversation));
    assert_eq!(harness.backend.open_agent_complete_observations().len(), 1);
    assert_eq!(ready.work.resolved_skills, Some(vec![]));
    assert_eq!(skills.calls.load(Ordering::Relaxed), 0);
    assert_eq!(
        ready
            .work
            .receipts
            .iter()
            .filter(|r| r.step == AgentWorkStep::OpenConversation)
            .count(),
        1
    );
}

//! Start with the actual preparation engine, then replay the owned home request.
use super::*;
use layer3_adapter::codex::{render_open_agent_plan, CodexConfig};
use layer3_adapter::wire::{
    v4::{MutationProvenance, RuntimeIdentity, WorktreeTarget},
    FencedRequest,
};
use layer3_adapter::{AgentHomeRequest, AgentOpenRequest, AgentSlot};

#[tokio::test]
async fn native_prepared_guidance_home_survives_owned_replay_without_identity_conflict() {
    for prompt in [
        crate::agent_lifecycle::guidance::managed_v3(),
        crate::agent_lifecycle::guidance::managed_v2(),
        crate::agent_lifecycle::guidance::GITHUB_API_V1,
        "",
    ] {
        let harness = Harness::new(vec![], 0, Duration::from_secs(60)).await;
        let pools = pools(&harness, &[]);
        let mut initial = reservation(&harness).await;
        let profile = &mut initial.plan.workspaces[0].agents[0];
        profile.content.system_prompt = prompt.into();
        profile.digest = content_digest(&profile.content).unwrap();
        let prepared = ready(&harness, &pools, initial).await;
        let workspace = &prepared.workspaces[0];
        let agent = &workspace.agents[0];
        let handle = RuntimeHandle::new(&prepared.runtime.as_ref().unwrap().runtime_id);
        let runtime_adapter = adapter(&harness, pools);
        let verified = prepare_step(
            runtime_adapter.as_ref(),
            "test",
            &prepared,
            &prepared_home_policy(),
        )
        .await
        .unwrap();
        assert_eq!(verified, prepared);
        let options = crate::sandbox::runtime_mapping::profile_runtime_options(
            &prepared.plan.workspaces[0].agents[0].content,
            &prepared.plan.profile.content,
            &agent.id,
            "/home/cma/workspace/.worktrees/wt-1",
        );
        let effect = layer2_core::DeterministicKeyTree::new(
            prepared.id.as_str(),
            format!("native-preparation:{}", prepared.id),
            1,
        )
        .supervisor_operation_key("open_agent_complete")
        .to_string();
        let request = AgentHomeRequest::new(&effect, options.clone(), prompt, Vec::new());
        let before = harness.backend.snapshot(&handle).await.unwrap();
        let home = &before.homes[&AgentSlot(agent.id.to_string())];
        assert_eq!(
            home.files
                .iter()
                .find(|file| file.path == "AGENTS.md")
                .unwrap()
                .bytes,
            prompt.as_bytes(),
            "the actual prepared home must contain the admitted profile bytes"
        );
        let runtime = prepared.runtime.as_ref().unwrap();
        let open = FencedRequest::new_v4(
            2,
            render_open_agent_plan(
                &request,
                WorktreeTarget {
                    workspace: "workspace".into(),
                    name: "wt-1".into(),
                },
                workspace.resolved_commit.clone().unwrap(),
                &CodexConfig::default(),
            )
            .unwrap(),
            MutationProvenance {
                originating_fence: 1,
                runtime: RuntimeIdentity {
                    sandbox_id: prepared.id.to_string(),
                    generation: runtime.provision_generation.unwrap(),
                    home_identity: prepared
                        .home
                        .as_ref()
                        .unwrap()
                        .attachment()
                        .unwrap()
                        .identity()
                        .unwrap(),
                    boot_id: runtime.boot_id.clone().unwrap(),
                },
                workspace_id: Some(workspace.id.to_string()),
            },
        );
        let replay = runtime_adapter
            .open_agent_complete(&handle, &open)
            .await
            .unwrap();
        assert_eq!(replay.authority_fence, 2);
        assert_eq!(replay.receipt.rt_op_id, effect);
        assert_eq!(
            Some(replay.receipt.conversation_id.0.as_ref()),
            agent.conversation_id.as_deref()
        );
        let (sender, _receiver) = tokio::sync::mpsc::channel(256);
        let retained_settings = layer3_adapter::RetainedAgentSettings::from(&options);
        let opened = runtime_adapter
            .reconnect_agent(
                &handle,
                2,
                &AgentOpenRequest::new(effect, options, None),
                retained_settings,
                agent.conversation_id.as_deref().unwrap(),
                sender,
            )
            .await
            .unwrap();
        assert_eq!(opened.conversation_id, agent.conversation_id);
        let after = harness.backend.snapshot(&handle).await.unwrap();
        assert_eq!(after.homes, before.homes);
        assert_eq!(after.worktrees, before.worktrees);
        assert_eq!(after.agents, before.agents);
        assert!(!after.credential_delivered);
        assert!(harness.actions.snapshot().is_empty());
    }
}

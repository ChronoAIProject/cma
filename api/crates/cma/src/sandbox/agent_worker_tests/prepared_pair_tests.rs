use super::*;
use layer3_adapter::codex::{render_open_agent_plan, CodexConfig};
use layer3_adapter::wire::v4::{MutationProvenance, OpenAgentCompleteRequest, WorktreeTarget};
use layer3_adapter::AgentHomeRequest;
mod batch_tests;
use batch_tests::use_adapter;

async fn prepared() -> (Harness, Agent) {
    prepared_with_prompt(crate::agent_lifecycle::guidance::managed_v2()).await
}

async fn prepared_with_prompt(prompt: &str) -> (Harness, Agent) {
    let harness = Harness::with_store_services_home(
        Arc::new(InMemorySandboxStore::default()),
        Arc::new(EmptyAgentSkillResolver),
        1,
        None,
        true,
    )
    .await;
    let mut profile = agent_profile(vec![]);
    profile.content.system_prompt = prompt.into();
    profile.digest = layer2_core::profiles::content_digest(&profile.content).unwrap();
    let origin = AgentOrigin::Lifecycle {
        operation_id: "prepared-lifecycle".into(),
    };
    let creation_key = format!(
        "lifecycle:{}",
        layer2_core::profiles::content_digest(&origin).unwrap()
    );
    let creation = harness
        .store
        .admit_agent(AgentAdmission {
            binding: None,
            created_by: None,
            owner: harness.workspace.owner.clone(),
            workspace_id: harness.workspace.id.clone(),
            agent_id: AgentId::generate(),
            worktree_id: WorktreeId::generate(),
            profile,
            capabilities: RuntimeCapabilities::new([RuntimeCapability::Conversation]),
            title: None,
            first_message: None,
            origin,
            creation_key,
            event_at: rfc3339_at(harness.now),
        })
        .await
        .unwrap();
    let id = creation.creation().agent.id.clone();
    // Seed the real retained resources and conversation with one authenticated
    // Open. Adoption must prove this same hierarchy under a later fence.
    let mut agent = harness.stored(&id).await;
    let parent = harness
        .store
        .get_sandbox(&agent.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let tree = harness
        .store
        .get_worktree(&agent.worktree_id)
        .await
        .unwrap()
        .unwrap();
    let fence = agent.work.next_fence;
    let key = layer2_core::DeterministicKeyTree::new(agent.id.as_str(), "fixture-warm-open", fence)
        .supervisor_operation_key("open_agent_complete");
    let home = AgentHomeRequest::new(
        key.as_str(),
        crate::sandbox::runtime_options(&agent, &parent, &tree),
        prompt,
        Vec::new(),
    );
    let payload = render_open_agent_plan(
        &home,
        WorktreeTarget {
            workspace: harness.workspace.name.clone(),
            name: tree.name.clone(),
        },
        harness.workspace.resolved_commit.clone().unwrap(),
        &CodexConfig::default(),
    )
    .unwrap();
    let runtime = harness
        .adapter
        .runtime_status(&harness.runtime)
        .await
        .unwrap();
    let request = OpenAgentCompleteRequest::new_v4(
        fence,
        payload,
        MutationProvenance {
            originating_fence: fence,
            runtime: runtime.ready_process_identity().unwrap(),
            workspace_id: Some(harness.workspace.id.to_string()),
        },
    );
    harness.backend.record_receiver_observations();
    let opened = harness
        .adapter
        .open_agent_complete(&harness.runtime, &request)
        .await
        .unwrap();
    assert_eq!(opened.authority_fence, fence);
    assert_eq!(opened.receipt.rt_op_id, key.as_str());
    assert_eq!(
        opened.receipt.resources.agent_id.as_str(),
        agent.id.as_str()
    );
    assert_eq!(opened.receipt.resources.worktree_path, tree.path);
    let revision = agent.revision;
    agent.work.warm_conversation_id = Some(opened.receipt.conversation_id.to_string());
    agent.work.resolved_skills = Some(vec![]);
    agent.work.step = AgentWorkStep::AddWorktree;
    agent.work.receipts.clear();
    agent.work.cleanup_debt.clear();
    agent.work.next_fence += 1;
    agent.revision += 1;
    harness
        .store
        .save_agent(revision, agent.clone())
        .await
        .unwrap();
    (harness, agent)
}

async fn claim(harness: &Harness, agent: &Agent, now: SystemTime) -> Agent {
    harness
        .store
        .claim_agent_work(
            &agent.id,
            "agent-worker",
            rfc3339_at(now),
            rfc3339_at(now + Duration::from_secs(30)),
        )
        .await
        .unwrap()
        .unwrap()
}

#[tokio::test]
async fn prepared_pair_retains_each_legacy_prompt_and_conversation() {
    for prompt in ["", crate::agent_lifecycle::guidance::GITHUB_API_V1] {
        let (harness, agent) = prepared_with_prompt(prompt).await;
        let claimed = claim(&harness, &agent, harness.now).await;
        harness
            .worker
            .replay_prepared_for_test(claimed, harness.now)
            .await
            .unwrap();
        let after = harness.stored(&agent.id).await;
        assert_eq!(after.profile, agent.profile);
        assert_eq!(after.work.step, AgentWorkStep::OpenConversation);
        assert_eq!(
            after.work.warm_conversation_id,
            agent.work.warm_conversation_id
        );
    }
}

#[tokio::test]
async fn prepared_pair_replays_both_resource_fences_with_one_fresh_observation() {
    let (mut harness, agent) = prepared().await;
    let observed = use_adapter(&mut harness, &agent, true);
    let claimed = claim(&harness, &agent, harness.now).await;
    let fence = claimed.work.lease.as_ref().unwrap().fence;
    harness
        .worker
        .replay_prepared_for_test(claimed, harness.now)
        .await
        .unwrap();
    assert_eq!(observed.inspections.load(Ordering::SeqCst), 1);
    let request = observed.requests.lock().unwrap()[0].clone();
    let receipt = observed.receipts.lock().unwrap()[0].clone();
    assert_eq!(observed.batches.load(Ordering::SeqCst), 1);
    assert_eq!(observed.individual.load(Ordering::SeqCst), 0);
    assert_eq!(request.authority_fence, fence);
    assert_eq!(receipt.authority_fence, fence);
    assert_eq!(receipt.receipt.rt_op_id, request.request.rt_op_id);
    assert_eq!(
        receipt.receipt.resources.agent_id.as_str(),
        agent.id.as_str()
    );
    assert_eq!(
        Some(receipt.receipt.conversation_id.to_string()),
        agent.work.warm_conversation_id
    );
    assert!(!receipt.receipt.output_stream_id.is_nil());
    let after = harness.stored(&agent.id).await;
    assert_eq!(after.work.step, AgentWorkStep::OpenConversation);
    assert!(after.work.cleanup_debt.is_empty());
    assert_eq!(after.work.receipts.len(), 2);
    assert_eq!(
        after.work.receipts[0].completed_at,
        after.work.receipts[1].completed_at
    );
    assert_eq!(
        after.work.warm_conversation_id,
        agent.work.warm_conversation_id
    );
    let snapshot = harness.backend.snapshot(&harness.runtime).await.unwrap();
    assert_eq!(
        (
            snapshot.worktrees.len(),
            snapshot.homes.len(),
            snapshot.agents.len()
        ),
        (1, 1, 1)
    );
    for _ in 0..3 {
        harness.run(&agent.id, harness.now).await;
    }
    let ready = harness.stored(&agent.id).await;
    assert_eq!(ready.status, AgentStatus::Ready);
    assert_eq!(
        ready.conversation.conversation_id,
        agent.work.warm_conversation_id
    );
}

#[tokio::test]
async fn prepared_pair_unknown_effect_retains_both_debts_and_replays_after_reclaim() {
    let (mut harness, agent) = prepared().await;
    let observed = use_adapter(&mut harness, &agent, true);
    observed.lose_response.store(true, Ordering::SeqCst);
    let claimed = claim(&harness, &agent, harness.now).await;
    harness
        .worker
        .replay_prepared_for_test(claimed, harness.now)
        .await
        .unwrap();
    let failed = harness.stored(&agent.id).await;
    assert_eq!(failed.work.step, AgentWorkStep::AddWorktree);
    assert_eq!(failed.work.cleanup_debt.len(), 2);
    assert!(failed.work.receipts.is_empty());
    assert!(failed.work.lease.is_none());
    assert_eq!(observed.receipts.lock().unwrap().len(), 1);
    assert_eq!(observed.individual.load(Ordering::SeqCst), 0);
    let later = harness.now + Duration::from_secs(2);
    let claimed = claim(&harness, &failed, later).await;
    harness
        .worker
        .replay_prepared_for_test(claimed, later)
        .await
        .unwrap();
    let completed = harness.stored(&agent.id).await;
    assert_eq!(completed.work.step, AgentWorkStep::OpenConversation);
    assert_eq!(completed.work.receipts.len(), 2);
    assert!(completed.work.cleanup_debt.is_empty());
    {
        let requests = observed.requests.lock().unwrap();
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[0].request, requests[1].request);
        assert_eq!(requests[0].provenance, requests[1].provenance);
        assert!(requests[1].authority_fence > requests[0].authority_fence);
        let receipts = observed.receipts.lock().unwrap();
        assert_eq!(receipts.len(), 2);
        assert_eq!(receipts[0].receipt, receipts[1].receipt);
    }
    let snapshot = harness.backend.snapshot(&harness.runtime).await.unwrap();
    assert_eq!(
        (
            snapshot.worktrees.len(),
            snapshot.homes.len(),
            snapshot.agents.len()
        ),
        (1, 1, 1)
    );
}

#[tokio::test]
async fn prepared_pair_debts_recover_through_ordinary_worker_when_proof_is_unavailable() {
    let (mut harness, agent) = prepared().await;
    let observed = use_adapter(&mut harness, &agent, true);
    observed.lose_response.store(true, Ordering::SeqCst);
    let claimed = claim(&harness, &agent, harness.now).await;
    harness
        .worker
        .replay_prepared_for_test(claimed, harness.now)
        .await
        .unwrap();
    // A retry whose inspection is unavailable cannot issue another transfer.
    let later = harness.now + Duration::from_secs(2);
    observed.refuse_inspection.store(true, Ordering::SeqCst);
    let pending = harness.stored(&agent.id).await;
    let claimed = claim(&harness, &pending, later).await;
    assert!(harness
        .worker
        .replay_prepared_for_test(claimed, later)
        .await
        .is_err());
    assert_eq!(observed.batches.load(Ordering::SeqCst), 1);
    let pending = harness.stored(&agent.id).await;
    assert_eq!(pending.work.cleanup_debt.len(), 2);
    assert!(pending.work.receipts.is_empty());
    observed.refuse_inspection.store(false, Ordering::SeqCst);
    let later = later + Duration::from_secs(31);
    assert!(harness.worker.run_one(&agent.id, later).await.unwrap());
    let completed = harness.stored(&agent.id).await;
    assert_eq!(completed.work.step, AgentWorkStep::OpenConversation);
    assert_eq!(completed.work.receipts.len(), 2);
    assert!(completed.work.cleanup_debt.is_empty());
    assert_eq!(observed.individual.load(Ordering::SeqCst), 0);
    assert_eq!(observed.batches.load(Ordering::SeqCst), 2);
}

#[tokio::test(start_paused = true)]
async fn prepared_pair_concurrent_first_prompt_publication_does_not_repeat_effects() {
    let (mut harness, agent) = prepared().await;
    let observed = use_adapter(&mut harness, &agent, true);
    observed.first_message_after_replay();
    let claimed = claim(&harness, &agent, harness.now).await;
    harness
        .worker
        .replay_prepared_for_test(claimed, harness.now)
        .await
        .unwrap();
    let completed = harness.stored(&agent.id).await;
    assert_eq!(completed.work.step, AgentWorkStep::OpenConversation);
    assert_eq!(
        completed.conversation.first_message.unwrap().text,
        "Inspect the workspace"
    );
    assert_eq!(
        completed.title.as_deref(),
        Some("Owner's title during startup")
    );
    assert_eq!(observed.requests.lock().unwrap().len(), 1);
    assert_eq!(observed.receipts.lock().unwrap().len(), 1);
    assert_eq!(observed.individual.load(Ordering::SeqCst), 0);
    assert_eq!(completed.work.receipts.len(), 2);
}

#[tokio::test]
async fn prepared_pair_refuses_stale_worker_and_stopped_parent_before_effects() {
    for pause in [false, true] {
        let (mut harness, agent) = prepared().await;
        let observed = use_adapter(&mut harness, &agent, true);
        let claimed = claim(&harness, &agent, harness.now).await;
        if pause {
            let mut parent = harness
                .store
                .get_sandbox(&agent.sandbox_id)
                .await
                .unwrap()
                .unwrap();
            let revision = parent.revision;
            parent.begin_pause(rfc3339_at(harness.now), None).unwrap();
            harness.store.save_sandbox(revision, parent).await.unwrap();
        } else {
            let mut current = claimed.clone();
            current.work.lease.as_mut().unwrap().holder = "successor".into();
            current.revision += 1;
            harness
                .store
                .save_agent(claimed.revision, current)
                .await
                .unwrap();
        }
        assert!(matches!(
            harness
                .worker
                .replay_prepared_for_test(claimed, harness.now)
                .await,
            Err(layer2_core::sandbox::SandboxStoreError::Conflict)
        ));
        assert!(observed.requests.lock().unwrap().is_empty());
        assert_eq!(observed.individual.load(Ordering::SeqCst), 0);
        assert!(harness.stored(&agent.id).await.work.receipts.is_empty());
    }
}

#[tokio::test(start_paused = true)]
async fn prepared_pair_does_not_publish_after_stop_or_worker_takeover_during_effects() {
    use super::startup_publication_tests::{interleave, Interleaving, StartupEffect};
    for action in [
        Interleaving::Stop,
        Interleaving::Holder,
        Interleaving::Fence,
        Interleaving::Expire,
    ] {
        let (mut harness, agent) = prepared().await;
        let backend = interleave(
            &mut harness,
            &agent,
            StartupEffect::PrepareResources,
            action,
        );
        let claimed = claim(&harness, &agent, harness.now).await;
        assert!(matches!(
            harness
                .worker
                .replay_prepared_for_test(claimed, harness.now)
                .await,
            Err(layer2_core::sandbox::SandboxStoreError::Conflict)
        ));
        assert_eq!(backend.matching_calls(), 1);
        let current = harness.stored(&agent.id).await;
        assert!(current.work.receipts.is_empty());
        assert_eq!(current.work.cleanup_debt.len(), 2);
        assert!(current.conversation.conversation_id.is_none());
    }
}

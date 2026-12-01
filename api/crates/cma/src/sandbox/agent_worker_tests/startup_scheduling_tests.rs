use super::*;
use layer2_core::agent_ownership::{ScopedCandidate, WorkScope, PROTOCOL_VERSION};
use layer2_core::sandbox::store::{AgentStartupClaim, AgentStartupReady, SandboxStoreError};

pub(super) async fn claim_memory_startup(harness: &Harness, agent: &Agent) -> AgentStartupClaim {
    try_claim_memory_startup(harness, agent)
        .await
        .expect("admitted startup should be claimable")
}

pub(super) async fn try_claim_memory_startup(
    harness: &Harness,
    agent: &Agent,
) -> Option<AgentStartupClaim> {
    let shard_id = layer2_core::sandbox_shard_id(agent.sandbox_id.as_str());
    let scope = WorkScope {
        member_instance_id: "fixture-startup-worker",
        protocol: PROTOCOL_VERSION,
        buckets: std::slice::from_ref(&shard_id),
        placement_revision: 1,
    };
    let candidate = ScopedCandidate {
        id: agent.id.clone(),
        sandbox_id: agent.sandbox_id.clone(),
        shard_id,
        placement_revision: scope.placement_revision,
    };
    harness
        .store
        .claim_in(&scope, &candidate, SystemTime::now(), None)
        .await
        .unwrap_or_else(|error| {
            panic!(
                "startup claim failed: {} ({:?})",
                error.store_error, error.detail
            )
        })
}

pub(super) async fn memory_startup_receipt(
    harness: &Harness,
    claim: &AgentStartupClaim,
) -> AgentStartupReady {
    use layer3_adapter::codex::{render_open_agent_plan, CodexConfig};
    use layer3_adapter::wire::v4::{
        MutationProvenance, OpenAgentCompleteRequest, RuntimeIdentity, WorktreeTarget,
    };
    use layer3_adapter::AgentHomeRequest;

    let key = claim
        .lease
        .effect_keys(claim.agent.id.as_str())
        .supervisor_operation_key("open_agent_complete")
        .to_string();
    let options = crate::sandbox::runtime_options(&claim.agent, &claim.sandbox, &claim.worktree);
    let home = AgentHomeRequest::new(
        &key,
        options,
        &claim.agent.profile.content.system_prompt,
        Vec::new(),
    );
    let payload = render_open_agent_plan(
        &home,
        WorktreeTarget {
            workspace: claim.workspace.name.clone(),
            name: claim.worktree.name.clone(),
        },
        claim.workspace.resolved_commit.clone().unwrap(),
        &CodexConfig::default(),
    )
    .unwrap();
    let request_sha256 = harness.store.pin_startup_open(claim, &payload).unwrap();
    let status = harness
        .adapter
        .runtime_status(&harness.runtime)
        .await
        .unwrap();
    let request = OpenAgentCompleteRequest::new_v4(
        claim.lease.op_fence,
        payload,
        MutationProvenance {
            originating_fence: claim.lease.originating_fence(),
            runtime: RuntimeIdentity {
                sandbox_id: status.sandbox_id,
                generation: status.generation,
                home_identity: status.home_identity,
                boot_id: status.boot_id,
            },
            workspace_id: Some(claim.workspace.id.to_string()),
        },
    );
    let reply = harness
        .adapter
        .open_agent_complete(&harness.runtime, &request)
        .await
        .unwrap();
    assert_eq!(reply.authority_fence, claim.lease.op_fence);
    assert_eq!(reply.receipt.rt_op_id, key);
    assert_eq!(
        reply.receipt.resources.agent_id.as_str(),
        claim.agent.id.as_str()
    );
    assert_eq!(reply.receipt.resources.worktree_path, claim.worktree.path);
    assert_eq!(
        reply.receipt.resources.branch,
        format!("cma/{}-{key}", claim.worktree.name)
    );
    assert_eq!(
        Some(&reply.receipt.resources.base_commit),
        claim.workspace.resolved_commit.as_ref()
    );
    AgentStartupReady {
        agent_id: claim.agent.id.clone(),
        open_request_sha256: request_sha256,
        authority_fence: claim.lease.op_fence,
        runtime_generation: 1,
        conversation_id: reply.receipt.conversation_id.to_string(),
        worktree_path: reply.receipt.resources.worktree_path,
        worktree_branch: reply.receipt.resources.branch,
        worktree_base_commit: reply.receipt.resources.base_commit,
        effect_key: key,
    }
}

#[tokio::test]
async fn worker_dispatch_fits_the_default_tokio_stack() {
    let harness = Harness::new(Arc::new(EmptyAgentSkillResolver)).await;
    let mut agent = harness.admit("startup-stack-budget", Vec::new()).await;
    // A stale observation must fit on the same stack as a runnable claim.
    agent.revision += 1;
    let worker = harness.worker.clone();
    let now = harness.now;
    std::thread::Builder::new()
        .stack_size(2 * 1024 * 1024)
        .spawn(move || {
            tokio::runtime::Builder::new_current_thread()
                .build()
                .unwrap()
                .block_on(async move {
                    let execution = worker.execute_claimed_for_test(agent, now);
                    assert!(std::mem::size_of_val(&execution) < 64 * 1024);
                    assert_eq!(Box::pin(execution).await, Err(SandboxStoreError::Conflict));
                });
        })
        .unwrap()
        .join()
        .unwrap();
}

#[tokio::test]
async fn fresh_agent_startup_publishes_one_open_for_its_worktree_home_and_conversation() {
    use layer2_core::sandbox::store::AgentStartupPublication;

    let harness = Harness::with_upgrade_support(Arc::new(EmptyAgentSkillResolver)).await;
    let admitted = harness.admit("fresh-scheduled", vec![]).await;
    assert!(admitted.work.warm_conversation_id.is_none());
    let claim = claim_memory_startup(&harness, &admitted).await;
    let proof = memory_startup_receipt(&harness, &claim).await;
    let repeated = memory_startup_receipt(&harness, &claim).await;
    assert_eq!(repeated, proof);
    let now = rfc3339_at(SystemTime::now());
    assert_eq!(
        harness
            .store
            .publish_startup_ready(&claim, &proof, &now)
            .await
            .unwrap(),
        AgentStartupPublication::Committed
    );
    assert_eq!(
        harness
            .store
            .publish_startup_ready(&claim, &proof, &now)
            .await
            .unwrap(),
        AgentStartupPublication::Replayed
    );
    let ready = harness.stored(&admitted.id).await;
    assert_eq!(ready.status, AgentStatus::Ready);
    assert!(ready.operation_lease().is_none());
    assert_eq!(
        ready.conversation.conversation_id.as_deref(),
        Some(proof.conversation_id.as_str())
    );
    assert_eq!(
        ready.conversation.runtime_generation,
        Some(proof.runtime_generation)
    );
    let snapshot = harness.backend.snapshot(&harness.runtime).await.unwrap();
    assert_eq!(snapshot.worktrees.len(), 1);
    assert_eq!(snapshot.homes.len(), 1);
    assert_eq!(snapshot.agents.len(), 1);
}

#[tokio::test]
async fn startup_drain_stops_at_retry_deadline_without_issuing_open_early() {
    let harness = Harness::with_upgrade_support(Arc::new(EmptyAgentSkillResolver)).await;
    let admitted = harness.admit("scheduled-retry", vec![]).await;
    let mut pending = admitted.clone();
    pending.revision += 1;
    pending.work.ready_at = rfc3339_at(SystemTime::now() + Duration::from_secs(30));
    harness
        .store
        .save_agent(admitted.revision, pending.clone())
        .await
        .unwrap();
    assert!(try_claim_memory_startup(&harness, &pending).await.is_none());
    assert_eq!(harness.stored(&admitted.id).await, pending);
    let snapshot = harness.backend.snapshot(&harness.runtime).await.unwrap();
    assert!(snapshot.worktrees.is_empty());
    assert!(snapshot.homes.is_empty());
    assert!(snapshot.agents.is_empty());

    let revision = pending.revision;
    pending.revision += 1;
    pending.work.ready_at = rfc3339_at(SystemTime::now());
    harness.store.save_agent(revision, pending).await.unwrap();
    let claim = claim_memory_startup(&harness, &admitted).await;
    assert_eq!(
        claim.lease.op_id,
        admitted
            .operation_lease()
            .expect("admitted startup custody")
            .op_id
    );
    let proof = memory_startup_receipt(&harness, &claim).await;
    assert_eq!(proof, memory_startup_receipt(&harness, &claim).await);
    let snapshot = harness.backend.snapshot(&harness.runtime).await.unwrap();
    assert_eq!(snapshot.worktrees.len(), 1);
    assert_eq!(snapshot.homes.len(), 1);
    assert_eq!(snapshot.agents.len(), 1);
}

#[tokio::test]
async fn worker_dispatches_the_original_command_released_by_ready() {
    use layer2_core::sandbox::agent_io::AgentCommandStore;
    use layer2_core::sandbox::store::AgentStartupPublication;

    let mut harness = Harness::with_upgrade_support(Arc::new(EmptyAgentSkillResolver)).await;
    harness.now = SystemTime::now();
    let agent = harness
        .admit_with_first_message("first-message", Vec::new(), Some("Inspect the workspace"))
        .await;
    let claim = claim_memory_startup(&harness, &agent).await;
    let receipt = claim.first_command.as_ref().unwrap();
    let proof = memory_startup_receipt(&harness, &claim).await;
    assert_eq!(
        harness
            .store
            .publish_startup_ready(&claim, &proof, &rfc3339_at(harness.now))
            .await
            .unwrap(),
        AgentStartupPublication::Committed
    );
    let ready = harness.stored(&agent.id).await;
    let writes = Arc::new(AtomicUsize::new(0));
    let input = ConversationInputSender::spawn(1, {
        let writes = writes.clone();
        move |input| {
            assert!(matches!(input, ConversationInput::RecoverablePrompt { .. }));
            writes.fetch_add(1, Ordering::SeqCst);
            async { Ok(()) }
        }
    });
    let _updates = harness.replace_input(&ready, proof.authority_fence, input);
    let worker =
        super::sdk_conformance_tests::command_worker_for_startup(&harness, "first-message").await;
    worker
        .run_scheduled(&receipt.envelope.command_id)
        .await
        .unwrap();
    let persisted = harness
        .store
        .get_command(&receipt.envelope.command_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(&persisted.receipt, receipt);
    assert!(persisted.work.lease.is_none());
    assert_eq!(
        persisted.work.dispatch.unwrap().turn_sequence,
        harness
            .stored(&agent.id)
            .await
            .conversation
            .active_turn
            .unwrap()
    );
    assert_eq!(writes.load(Ordering::SeqCst), 1);
    assert_eq!(
        harness
            .store
            .agent_log(&agent.id, 0, 40)
            .await
            .unwrap()
            .iter()
            .filter(|entry| matches!(entry.kind, AgentLogKind::OwnerMessage { .. }))
            .count(),
        1,
    );
}

#[tokio::test]
async fn startup_without_a_first_prompt_releases_no_command() {
    use layer2_core::sandbox::agent_io::AgentCommandWorkerStore;
    use layer2_core::sandbox::store::{AgentStartupPublication, PageRequest};

    let mut harness = Harness::with_upgrade_support(Arc::new(EmptyAgentSkillResolver)).await;
    harness.now = SystemTime::now();
    let agent = harness
        .admit("startup-without-first-prompt", Vec::new())
        .await;
    let claim = claim_memory_startup(&harness, &agent).await;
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
    assert_eq!(harness.stored(&agent.id).await.status, AgentStatus::Ready);
    assert!(harness
        .store
        .command_work_page(&PageRequest::default())
        .await
        .unwrap()
        .items
        .is_empty());
}

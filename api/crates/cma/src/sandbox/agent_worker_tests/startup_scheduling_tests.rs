use super::*;
use layer2_core::agent_ownership::{ScopedCandidate, WorkScope, PROTOCOL_VERSION};
use layer2_core::sandbox::store::{AgentStartupClaim, AgentStartupReady, SandboxStoreError};

use super::first_message_contention_tests::scoped_startup::StartupOnly;
use super::lifecycle_failure_tests::acquisition_backoff::memory_startup_persistence;
use crate::sandbox::agent_worker::support::effects::{
    AgentOperationClaim, ScopedAgentConnections, ScopedAgentOperations,
};
use crate::sandbox::agent_worker::ConnectionSweep;

pub(super) fn install_memory_startup(worker: &Arc<AgentWorker>, store: Arc<InMemorySandboxStore>) {
    worker
        .install_agent_persistence(
            ScopedAgentOperations {
                controls: Arc::new(StartupOnly),
                connections: Arc::new(MemoryStartupConnections(Arc::downgrade(worker))),
            },
            memory_startup_persistence(store),
            layer3_adapter::codex::CodexConfig::default(),
        )
        .unwrap();
}

struct MemoryStartupConnections(std::sync::Weak<AgentWorker>);

#[async_trait::async_trait]
impl ScopedAgentConnections for MemoryStartupConnections {
    async fn reconcile_in(
        &self,
        _: &WorkScope<'_>,
        _: SystemTime,
    ) -> Result<usize, SandboxStoreError> {
        panic!("the scoped memory startup fixture does not drive recovery")
    }

    async fn reconcile_slice_in(
        &self,
        _: &WorkScope<'_>,
        _: SystemTime,
        _: &mut ConnectionSweep,
    ) -> Result<bool, SandboxStoreError> {
        panic!("the scoped memory startup fixture does not drive recovery")
    }

    async fn attach_ready(
        &self,
        claim: &AgentOperationClaim,
        proof: &AgentStartupReady,
    ) -> Result<(), SandboxStoreError> {
        let worker = self.0.upgrade().ok_or(SandboxStoreError::Conflict)?;
        let startup = claim
            .startup
            .as_deref()
            .ok_or(SandboxStoreError::Conflict)?;
        worker.attach_memory_startup(startup, proof).await
    }
}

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
    let operation_id = layer2_core::DeterministicKeyTree::ingress_scope_key(
        admitted.owner.as_str(),
        "start_agent",
        &admitted.creation_key,
    );
    let mut pending = harness.stored(&admitted.id).await;
    pending.revision += 1;
    pending.work.ready_at = rfc3339_at(SystemTime::now() + Duration::from_secs(30));
    harness
        .store
        .save_agent(admitted.revision, pending.clone())
        .await
        .unwrap();
    let admitted_lease = harness
        .store
        .startup_lease_for_test(&admitted.id)
        .expect("the admitted startup lease");
    assert_eq!(admitted_lease.op_id, operation_id);
    assert_eq!(pending.operation_lease(), Some(&admitted_lease));
    assert!(try_claim_memory_startup(&harness, &pending).await.is_none());
    assert_eq!(harness.stored(&admitted.id).await, pending);
    let snapshot = harness.backend.snapshot(&harness.runtime).await.unwrap();
    assert!(snapshot.worktrees.is_empty());
    assert!(snapshot.homes.is_empty());
    assert!(snapshot.agents.is_empty());

    let mut pending = harness.stored(&admitted.id).await;
    let revision = pending.revision;
    pending.revision += 1;
    pending.work.ready_at = rfc3339_at(SystemTime::now());
    harness.store.save_agent(revision, pending).await.unwrap();
    let claim = claim_memory_startup(&harness, &admitted).await;
    assert_eq!(claim.lease.op_id, operation_id);
    assert_eq!(
        harness.store.startup_custody(&claim, None).await.unwrap(),
        Some(claim.lease.clone())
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
    use cma_core_store::agent_command_store::AgentCommandStore;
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
    use cma_core_store::agent_command_worker_store::AgentCommandWorkerStore;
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

pub(super) async fn first_message_write_conflicts_retry_without_retaining_eighteen_minute_lease() {
    use super::first_message_contention_tests::scoped_startup;
    use cma_core_store::agent_command_store::AgentCommandStore;
    use layer2_core::ids::AgentCommandId;
    use layer2_core::sandbox::agent_io::CommandLedgerError;
    use mongodb::{bson::doc, options::ClientOptions, Client};

    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").expect("disposable replica set");
    let admin = Client::with_uri_str(&uri).await.unwrap().database("admin");
    for failures in [1_i32, 40, 45] {
        let app = format!(
            "cma-first-message-contention-{}",
            uuid::Uuid::new_v4().simple()
        );
        let mut options = ClientOptions::parse(&uri).await.unwrap();
        options.app_name = Some(app.clone());
        let mut fixture =
            scoped_startup::Fixture::new(Client::with_options(options).unwrap()).await;
        let agent = fixture
            .harness
            .admit_with_first_message("write-conflict", Vec::new(), Some("Run checks once"))
            .await;
        fixture.run_startup(&agent.id).await;
        assert_eq!(fixture.wake.try_recv().unwrap(), agent.id);
        let original = fixture.command(&agent).await.unwrap();
        let id = AgentCommandId(original.get_str("_id").unwrap().into());
        let authority = fixture.authority(&agent).await;
        let worker = super::sdk_conformance_tests::command_worker_for_startup(
            &fixture.harness,
            "first-command-contention",
        )
        .await;
        admin
            .run_command(doc! {
                "configureFailPoint": "failCommand", "mode": { "times": failures },
                "data": { "failCommands": ["update"], "appName": &app,
                    "errorCode": 112_i32, "errorLabels": ["TransientTransactionError"] },
            })
            .await
            .unwrap();
        let outcome = authority.run(worker.run_scheduled(&id)).await;
        admin
            .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
            .await
            .unwrap();
        if failures == 1 {
            outcome.unwrap().unwrap();
        } else {
            assert!(matches!(
                outcome.unwrap(),
                Err(CommandLedgerError::Conflict)
            ));
            assert_eq!(fixture.command(&agent).await.unwrap(), original);
            let pending = fixture
                .harness
                .store
                .get_command(&id)
                .await
                .unwrap()
                .unwrap();
            assert!(pending.work.lease.is_none());
            assert!(pending.work.dispatch.is_none());
            assert!(fixture.harness.backend.prompt_acceptances().is_empty());
            authority
                .run(worker.run_scheduled(&id))
                .await
                .unwrap()
                .unwrap();
        }
        let final_command = fixture.command(&agent).await.unwrap();
        assert_eq!(final_command.get("_id"), original.get("_id"));
        assert_eq!(
            final_command.get("startup_release_fence"),
            original.get("startup_release_fence")
        );
        let decoded = fixture
            .harness
            .store
            .get_command(&id)
            .await
            .unwrap()
            .unwrap();
        assert!(decoded.work.lease.is_none());
        assert!(decoded.work.dispatch.is_some());
        assert_eq!(fixture.harness.backend.prompt_acceptances().len(), 1);
        assert_eq!(
            fixture
                .harness
                .store
                .agent_log(&agent.id, 0, 100)
                .await
                .unwrap()
                .iter()
                .filter(|entry| matches!(entry.kind, AgentLogKind::OwnerMessage { .. }))
                .count(),
            1
        );
        fixture.database.drop().await.unwrap();
    }
}

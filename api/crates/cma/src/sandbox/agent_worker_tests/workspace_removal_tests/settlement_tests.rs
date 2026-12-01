use super::settlement_fixture::{OwnerStopTestStore, ProofTestBackend};
use super::*;
use crate::sandbox::agent_process_proof::{parents_permit_close_proof, CloseProofPurpose};
use layer2_core::sandbox::store::AgentWorkPublication;
use layer2_core::sandbox::AgentLogProjectionState;
use layer2_core::{Authorization, Caller, Capability};

struct SettlementFixture {
    harness: Harness,
    store: Arc<OwnerStopTestStore>,
    proof_backend: Arc<ProofTestBackend>,
    agent: Agent,
    turn: u64,
}

impl SettlementFixture {
    async fn working_agent() -> Self {
        let mut harness = Harness::with_upgrade_support(Arc::new(EmptyAgentSkillResolver)).await;
        let sandbox = harness
            .store
            .get_sandbox(&harness.workspace.sandbox_id)
            .await
            .unwrap()
            .unwrap();
        let proof_backend = ProofTestBackend::new(harness.backend.clone());
        let adapter = Arc::new(skill_home::with_bound_home(
            CodexAdapter::new(proof_backend.clone(), CodexSandboxSpec::default()),
            sandbox.lifecycle.home.as_deref().unwrap(),
        ));
        let store = OwnerStopTestStore::new(harness.store.clone());
        let operations =
            AgentOperationService::new(harness.store.clone(), harness.registry.clone());
        let mut config = AgentWorkerConfig::new("agent-worker", DEPLOYMENT_ID);
        config.lease_duration = Duration::from_secs(30);
        config.retry_delay = Duration::from_secs(1);
        config.open_timeout = Duration::from_secs(2);
        config.owner_stop_settlement_enabled = true;
        harness.adapter = adapter.clone();
        harness.worker = AgentWorker::new(
            AgentWorkerDependencies {
                store: store.clone(),
                adapter,
                skills: Arc::new(EmptyAgentSkillResolver),
                registry: harness.registry.clone(),
                updates: harness.updates.clone(),
                operations: operations.clone(),
            },
            config,
        );
        let agent = harness.admit("working-removal", Vec::new()).await;
        let ready = harness.drive_ready(&agent.id).await;
        let caller = Caller {
            subject: ready.owner.clone(),
            authorization: Authorization::new([Capability::UseOwnSandboxes]),
        };
        operations
            .send_message(
                &caller,
                &ready.id,
                "Stream reply before workspace delete".into(),
            )
            .await
            .unwrap();
        let working = harness.stored(&agent.id).await;
        let turn = working.conversation.active_turn.expect("active turn");
        assert_eq!(working.status, AgentStatus::Working);
        Self {
            harness,
            store,
            proof_backend,
            agent: working,
            turn,
        }
    }

    async fn drive_to_publish_stopped_in_removing_workspace(&self) -> Agent {
        let removing = self
            .harness
            .store
            .begin_workspace_removal(
                &self.harness.workspace.id,
                &self.harness.workspace.owner,
                rfc3339_at(self.harness.now),
            )
            .await
            .unwrap();
        assert_eq!(removing.status, WorkspaceStatus::Removing);
        workspace_worker(&self.harness)
            .run_one(&self.harness.workspace.id, self.harness.now)
            .await
            .unwrap();
        // FenceInteraction -> CloseProcess -> PublishStopped
        self.harness.run(&self.agent.id, self.harness.now).await;
        self.harness.run(&self.agent.id, self.harness.now).await;
        let pending = self.harness.stored(&self.agent.id).await;
        assert_eq!(pending.status, AgentStatus::Working);
        assert_eq!(pending.work.step, AgentWorkStep::PublishStopped);
        assert_eq!(pending.conversation.active_turn, Some(self.turn));
        pending
    }

    async fn assert_settled_once(&self, expected_status: AgentStatus) {
        let stored = self.harness.stored(&self.agent.id).await;
        assert_eq!(stored.status, expected_status);
        assert_eq!(stored.conversation.active_turn, None);
        let log = self
            .harness
            .store
            .agent_log(&self.agent.id, 0, 100)
            .await
            .unwrap();
        let interrupted: Vec<_> = log
            .iter()
            .filter(|entry| {
                matches!(
                    entry.kind,
                    AgentLogKind::TurnInterrupted { turn_sequence } if turn_sequence == self.turn
                )
            })
            .collect();
        assert_eq!(interrupted.len(), 1, "expected exactly one TurnInterrupted");
        let mut projection = AgentLogProjectionState::default();
        for entry in &log {
            projection
                .observe(&stored, entry, AgentLogProjectionState::queued_owner(entry))
                .unwrap();
        }
        projection.validate_aggregate(&stored).unwrap();
    }
}

#[tokio::test]
async fn removing_workspace_permits_stop_settlement_and_refuses_restart_admission() {
    let fixture = SettlementFixture::working_agent().await;
    let agent = &fixture.agent;
    let sandbox = fixture
        .harness
        .store
        .get_sandbox(&agent.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let mut workspace = fixture
        .harness
        .store
        .begin_workspace_removal(
            &agent.workspace_id,
            &agent.owner,
            rfc3339_at(fixture.harness.now),
        )
        .await
        .unwrap();
    let worktree = fixture
        .harness
        .store
        .get_worktree(&agent.worktree_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(workspace.status, WorkspaceStatus::Removing);

    for (status, settle_stop, admit_restart) in [
        (WorkspaceStatus::Removing, true, false),
        (WorkspaceStatus::Ready, true, true),
        (WorkspaceStatus::Preparing, false, false),
        (WorkspaceStatus::Failed, false, false),
        (WorkspaceStatus::Removed, false, false),
    ] {
        workspace.status = status;
        assert_eq!(
            parents_permit_close_proof(
                agent,
                &sandbox,
                &workspace,
                &worktree,
                CloseProofPurpose::SettleStop,
            ),
            settle_stop,
            "Stop settlement for {status:?} Workspace",
        );
        assert_eq!(
            parents_permit_close_proof(
                agent,
                &sandbox,
                &workspace,
                &worktree,
                CloseProofPurpose::AdmitRestart,
            ),
            admit_restart,
            "Restart admission for {status:?} Workspace",
        );
    }
}

#[tokio::test]
async fn publish_stopped_retries_transient_receipt_parent_and_provider_errors_before_settling() {
    let fixture = SettlementFixture::working_agent().await;
    fixture
        .drive_to_publish_stopped_in_removing_workspace()
        .await;

    fixture.store.receipt_failures.lock().unwrap().extend([
        SandboxStoreError::Unavailable("receipt lookup timed out".into()),
        SandboxStoreError::Conflict,
    ]);
    fixture
        .store
        .workspace_read_failures
        .lock()
        .unwrap()
        .push_back(SandboxStoreError::Unavailable(
            "workspace read timed out".into(),
        ));
    fixture
        .proof_backend
        .status_failures
        .lock()
        .unwrap()
        .push_back(AdapterError::Unavailable("runtime status timeout".into()));
    fixture
        .store
        .publish_outcomes
        .lock()
        .unwrap()
        .push_back(Ok(AgentWorkPublication::KnownAborted));

    for attempt in 1..=5_u32 {
        let now = fixture.harness.now + Duration::from_secs(u64::from(attempt - 1) * 5);
        assert!(fixture
            .harness
            .worker
            .run_one(&fixture.agent.id, now)
            .await
            .unwrap());
        let after = fixture.harness.stored(&fixture.agent.id).await;
        assert_eq!(
            after.status,
            AgentStatus::Working,
            "attempt {attempt} must not commit unsettled Stopped"
        );
        assert_eq!(after.work.step, AgentWorkStep::PublishStopped);
        assert_eq!(after.conversation.active_turn, Some(fixture.turn));
        assert_eq!(after.work.attempts, attempt);
    }

    let final_now = fixture.harness.now + Duration::from_secs(30);
    assert!(fixture
        .harness
        .worker
        .run_one(&fixture.agent.id, final_now)
        .await
        .unwrap());
    fixture.assert_settled_once(AgentStatus::Stopped).await;
    assert_eq!(fixture.store.try_publish_calls.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn publish_stopped_keeps_unsettled_turn_without_stop_receipt_or_active_parent() {
    let fixture = SettlementFixture::working_agent().await;
    fixture
        .drive_to_publish_stopped_in_removing_workspace()
        .await;
    fixture.store.has_receipt.store(false, Ordering::SeqCst);
    assert!(fixture
        .harness
        .worker
        .run_one(&fixture.agent.id, fixture.harness.now)
        .await
        .unwrap());
    let stopped = fixture.harness.stored(&fixture.agent.id).await;
    assert_eq!(stopped.status, AgentStatus::Stopped);
    assert_eq!(stopped.conversation.active_turn, Some(fixture.turn));
    assert_eq!(fixture.store.try_publish_calls.load(Ordering::SeqCst), 0);

    let retiring_fixture = SettlementFixture::working_agent().await;
    retiring_fixture
        .drive_to_publish_stopped_in_removing_workspace()
        .await;
    let mut sandbox = retiring_fixture
        .harness
        .store
        .get_sandbox(&retiring_fixture.agent.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let expected = sandbox.revision;
    sandbox.status = SandboxStatus::Retiring;
    sandbox.runtime = None;
    sandbox.revision += 1;
    retiring_fixture
        .harness
        .store
        .save_sandbox(expected, sandbox)
        .await
        .unwrap();
    assert!(retiring_fixture
        .harness
        .worker
        .run_one(&retiring_fixture.agent.id, retiring_fixture.harness.now)
        .await
        .unwrap());
    let stopped = retiring_fixture
        .harness
        .stored(&retiring_fixture.agent.id)
        .await;
    assert_eq!(stopped.status, AgentStatus::Stopped);
    assert_eq!(
        stopped.conversation.active_turn,
        Some(retiring_fixture.turn)
    );
    assert_eq!(
        retiring_fixture
            .store
            .try_publish_calls
            .load(Ordering::SeqCst),
        0
    );
}

#[tokio::test]
async fn workspace_removal_settles_active_turn_once_and_preserves_replay_after_deletion() {
    let fixture = SettlementFixture::working_agent().await;
    fixture
        .harness
        .store
        .begin_workspace_removal(
            &fixture.harness.workspace.id,
            &fixture.harness.workspace.owner,
            rfc3339_at(fixture.harness.now),
        )
        .await
        .unwrap();
    let mut complete = false;
    for tick in 0..40 {
        let now = fixture.harness.now + Duration::from_secs(tick);
        workspace_worker(&fixture.harness)
            .run_one(&fixture.harness.workspace.id, now)
            .await
            .unwrap();
        let workspace = fixture
            .harness
            .store
            .get_workspace(&fixture.harness.workspace.id)
            .await
            .unwrap()
            .unwrap();
        if workspace.status == WorkspaceStatus::Removed {
            complete = true;
            break;
        }
        fixture
            .harness
            .worker
            .run_one(&fixture.agent.id, now)
            .await
            .unwrap();
    }
    assert!(complete, "workspace removal did not complete");
    fixture.assert_settled_once(AgentStatus::Deleted).await;
    let log_after_first = fixture
        .harness
        .store
        .agent_log(&fixture.agent.id, 0, 100)
        .await
        .unwrap();

    // Repeating removal is idempotent and never appends another terminal event.
    let repeated = fixture
        .harness
        .store
        .begin_workspace_removal(
            &fixture.harness.workspace.id,
            &fixture.harness.workspace.owner,
            rfc3339_at(fixture.harness.now + Duration::from_secs(60)),
        )
        .await
        .unwrap();
    assert_eq!(repeated.status, WorkspaceStatus::Removed);
    assert!(!workspace_worker(&fixture.harness)
        .run_one(
            &fixture.harness.workspace.id,
            fixture.harness.now + Duration::from_secs(60),
        )
        .await
        .unwrap());
    let log_after_repeat = fixture
        .harness
        .store
        .agent_log(&fixture.agent.id, 0, 100)
        .await
        .unwrap();
    assert_eq!(log_after_repeat, log_after_first);
    fixture.assert_settled_once(AgentStatus::Deleted).await;
}

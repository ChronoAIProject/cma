use super::settlement_fixture::{ProofTestBackend, StopFault};
use super::*;
use crate::sandbox::agent_process_proof::{parents_permit_close_proof, CloseProofPurpose};
use crate::sandbox::agent_worker::ScheduleOutcome;
use crate::sandbox::agent_worker_tests::cleanup_scheduling_tests::ScopedDeleteFixture;
use layer2_core::agent_ownership::AgentPlacementTarget;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::{
    AgentConversationMutation, AgentStopRequest, SandboxMutationGuard,
};
use layer2_core::sandbox::AgentLogProjectionState;
use std::collections::VecDeque;

mod removal_reply_loss;

struct SettlementFixture {
    scoped: ScopedDeleteFixture,
    faults: Arc<Mutex<VecDeque<StopFault>>>,
    agent: Agent,
    turn: u64,
}

impl SettlementFixture {
    async fn working_agent() -> Self {
        let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
        Self::with_client(mongodb::Client::with_uri_str(uri).await.unwrap()).await
    }

    async fn with_client(client: mongodb::Client) -> Self {
        let faults = Arc::new(Mutex::new(VecDeque::new()));
        let backend_faults = faults.clone();
        let scoped = ScopedDeleteFixture::with_client(
            client,
            Some(Box::new(move |backend| {
                Arc::new(ProofTestBackend {
                    backend,
                    faults: backend_faults,
                })
            })),
        )
        .await;
        let harness = &scoped.harness;
        let admitted = harness.admit("working-removal", Vec::new()).await;
        assert_eq!(
            scoped.run(&scoped.candidate(&admitted.id).await).await,
            ScheduleOutcome::Completed
        );
        let ready = harness.stored(&admitted.id).await;
        assert_eq!(ready.status, AgentStatus::Ready);
        let sandbox = harness
            .store
            .get_sandbox(&ready.sandbox_id)
            .await
            .unwrap()
            .unwrap();
        let authority = scoped
            .coordinator
            .acquire_target(&AgentPlacementTarget {
                agent_id: ready.id.clone(),
                sandbox_id: ready.sandbox_id.clone(),
            })
            .await
            .unwrap()
            .unwrap();
        let at = rfc3339_at(SystemTime::now());
        let turn = ready.conversation.last_seq + 1;
        let mut working = ready.clone();
        working
            .transition(AgentStatus::Working, at.clone(), None)
            .unwrap();
        working.conversation.active_turn = Some(turn);
        working.conversation.last_seq += 2;
        authority
            .run(
                harness
                    .store
                    .commit_agent_conversation(AgentConversationMutation {
                        settings_fence: None,
                        command_claim: None,
                        execution_fence: None,
                        trigger_execution_fence: None,
                        admission_guard: Some(SandboxMutationGuard::capture(&sandbox)),
                        expected_agent_revision: ready.revision,
                        expected_last_seq: ready.conversation.last_seq,
                        runtime_generation: ready.conversation.runtime_generation.unwrap(),
                        agent: working,
                        appended_at: at,
                        agent_logs: vec![
                            AgentLogKind::TurnStarted {
                                turn_sequence: turn,
                                origin_key: None,
                                model: None,
                            },
                            AgentLogKind::OwnerMessage {
                                content: "Stream reply before workspace delete".into(),
                            },
                        ],
                    }),
            )
            .await
            .unwrap()
            .unwrap();
        let agent = harness.stored(&admitted.id).await;
        assert_eq!(agent.status, AgentStatus::Working);
        assert_eq!(agent.conversation.active_turn, Some(turn));
        Self {
            scoped,
            faults,
            agent,
            turn,
        }
    }

    async fn begin_stop(&self) -> ActiveOpLease {
        let harness = &self.scoped.harness;
        let at = rfc3339_at(SystemTime::now());
        let removing = harness
            .store
            .begin_workspace_removal(&self.agent.workspace_id, &self.agent.owner, at.clone())
            .await
            .unwrap();
        assert_eq!(removing.status, WorkspaceStatus::Removing);
        harness
            .store
            .schedule_agent_stop(AgentStopRequest {
                target: AgentControlTarget::from(&self.agent),
                reason: AgentStopReason::Owner,
                requested_at: at,
            })
            .await
            .unwrap();

        // Admission seals the active turn. Stopped still requires receiver finality.
        let pending = harness.stored(&self.agent.id).await;
        let lease = self.scoped.lease(&self.agent.id).await;
        assert_eq!(lease.op_kind, MajorOpKind::StopAgent);
        assert_eq!(lease.phase, OpExecPhase::Executing);
        assert_eq!(pending.requested_stop_reason, Some(AgentStopReason::Owner));
        self.assert_settled_once(AgentStatus::Stopping).await;
        assert!(!self
            .scoped
            .row(&self.agent.id)
            .await
            .contains_key("owner_stop_acknowledgement"));
        lease
    }

    async fn assert_pending(&self, admitted: &ActiveOpLease) {
        let lease = self.scoped.lease(&self.agent.id).await;
        assert_eq!(lease.op_kind, MajorOpKind::StopAgent);
        assert_eq!(lease.op_id, admitted.op_id);
        assert_eq!(lease.originating_fence(), admitted.originating_fence());
        assert_eq!(lease.deadline_at_ms, admitted.deadline_at_ms);
        assert!(!self
            .scoped
            .row(&self.agent.id)
            .await
            .contains_key("owner_stop_acknowledgement"));
        self.assert_settled_once(AgentStatus::Stopping).await;
    }

    async fn assert_settled_once(&self, expected_status: AgentStatus) {
        let harness = &self.scoped.harness;
        let stored = harness.stored(&self.agent.id).await;
        assert_eq!(stored.status, expected_status);
        assert_eq!(stored.conversation.active_turn, None);
        let log = harness
            .store
            .agent_log(&self.agent.id, 0, 100)
            .await
            .unwrap();
        let interrupted = log
            .iter()
            .filter(|entry| {
                matches!(entry.kind,
                AgentLogKind::TurnInterrupted { turn_sequence } if turn_sequence == self.turn)
            })
            .count();
        assert_eq!(interrupted, 1, "expected exactly one TurnInterrupted");
        let mut projection = AgentLogProjectionState::default();
        for entry in &log {
            projection
                .observe(&stored, entry, AgentLogProjectionState::queued_owner(entry))
                .unwrap();
        }
        projection.validate_aggregate(&stored).unwrap();
    }

    async fn finish_stop(&self, admitted: &ActiveOpLease) -> Agent {
        let candidate = self.scoped.candidate(&self.agent.id).await;
        assert_eq!(
            self.scoped.run(&candidate).await,
            ScheduleOutcome::Completed
        );
        self.assert_settled_once(AgentStatus::Stopped).await;
        let harness = &self.scoped.harness;
        let stopped = harness.stored(&self.agent.id).await;
        let acknowledgement = harness
            .store
            .read_owner_stop_acknowledgement(&stopped)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(acknowledgement.stop.operation_id, admitted.op_id);
        assert_eq!(
            acknowledgement.stop.originating_fence,
            admitted.originating_fence()
        );
        assert_eq!(acknowledgement.stop.agent_id, self.agent.id);
        assert_eq!(acknowledgement.stop.workspace_id, self.agent.workspace_id);
        assert_eq!(
            Some(&acknowledgement.conversation_id),
            stopped.conversation.conversation_id.as_ref()
        );
        stopped
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn removing_workspace_permits_stop_settlement_and_refuses_restart_admission() {
    let fixture = SettlementFixture::working_agent().await;
    let agent = &fixture.agent;
    let sandbox = fixture
        .scoped
        .harness
        .store
        .get_sandbox(&agent.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let mut workspace = fixture
        .scoped
        .harness
        .store
        .begin_workspace_removal(
            &agent.workspace_id,
            &agent.owner,
            rfc3339_at(SystemTime::now()),
        )
        .await
        .unwrap();
    let worktree = fixture
        .scoped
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
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn stop_retries_provider_and_acknowledgement_failures_before_publishing_stopped() {
    for fault in [
        StopFault::ProviderUnavailable,
        StopFault::AcknowledgementLost,
        StopFault::StaleAcknowledgement,
    ] {
        let fixture = SettlementFixture::working_agent().await;
        let admitted = fixture.begin_stop().await;
        let candidate = fixture.scoped.candidate(&fixture.agent.id).await;
        fixture.faults.lock().unwrap().push_back(fault);
        assert_eq!(
            fixture.scoped.run(&candidate).await,
            ScheduleOutcome::Completed
        );
        assert!(fixture.faults.lock().unwrap().is_empty());
        fixture.assert_pending(&admitted).await;
        let pending = fixture.scoped.harness.stored(&fixture.agent.id).await;
        assert_eq!(pending.work.attempts, 1);
        let due = layer2_core::seconds_from_rfc3339(&pending.work.ready_at).unwrap();
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        tokio::time::sleep(Duration::from_secs(due.saturating_sub(now))).await;
        fixture.finish_stop(&admitted).await;
        fixture.scoped.database.drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn stop_keeps_custody_when_parent_changes_after_provider_acknowledgement() {
    let fixture = SettlementFixture::working_agent().await;
    let admitted = fixture.begin_stop().await;
    let harness = &fixture.scoped.harness;
    let workspace = harness
        .store
        .get_workspace(&fixture.agent.workspace_id)
        .await
        .unwrap()
        .unwrap();
    fixture
        .faults
        .lock()
        .unwrap()
        .push_back(StopFault::WorkspaceRevisionChanged {
            store: harness.store.clone(),
            workspace: Box::new(workspace),
        });
    let candidate = fixture.scoped.candidate(&fixture.agent.id).await;
    assert_eq!(fixture.scoped.run(&candidate).await, ScheduleOutcome::Idle);
    assert!(fixture.faults.lock().unwrap().is_empty());
    fixture.assert_pending(&admitted).await;
    fixture.finish_stop(&admitted).await;
    fixture.scoped.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a failpoint-enabled replica set"]
async fn stop_replays_exact_result_after_publication_aborts() {
    check_stop_publication_failure(false).await;
    check_stop_publication_failure(true).await;
}

async fn check_stop_publication_failure(transient: bool) {
    use mongodb::{bson::doc, options::ClientOptions, Client};

    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap();
    let app_name = format!("cma_stop_publish_{}", uuid::Uuid::new_v4().simple());
    let mut options = ClientOptions::parse(uri).await.unwrap();
    options.app_name = Some(app_name.clone());
    let client = Client::with_options(options).unwrap();
    let fixture = SettlementFixture::with_client(client.clone()).await;
    let admitted = fixture.begin_stop().await;
    let candidate = fixture.scoped.candidate(&fixture.agent.id).await;
    fixture
        .faults
        .lock()
        .unwrap()
        .push_back(StopFault::PublicationAborted {
            client: client.clone(),
            app_name,
            transient,
        });
    let result = fixture.scoped.try_run(&candidate).await;
    client
        .database("admin")
        .run_command(doc! {
            "configureFailPoint": "failCommand", "mode": "off",
        })
        .await
        .unwrap();
    assert!(fixture.faults.lock().unwrap().is_empty());
    if transient {
        assert_eq!(result.unwrap(), ScheduleOutcome::Completed);
        fixture.assert_settled_once(AgentStatus::Stopped).await;
    } else {
        assert!(
            result.is_err(),
            "the publication attempt must report the aborted write"
        );
        fixture.assert_pending(&admitted).await;
        fixture.finish_stop(&admitted).await;
    }
    fixture.scoped.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn workspace_removal_settles_active_turn_once_and_preserves_replay_after_deletion() {
    let fixture = SettlementFixture::working_agent().await;
    let harness = &fixture.scoped.harness;
    let sandbox_id = harness.workspace.sandbox_id.as_str();
    // The shared Harness inserts an already-Active Sandbox. Numbered creation
    // writes this routing field before a scoped Workspace worker can claim it.
    let routed = fixture
        .scoped
        .database
        .collection::<mongodb::bson::Document>("sandboxes")
        .update_one(
            mongodb::bson::doc! {"_id": sandbox_id},
            mongodb::bson::doc! {
                "$set": {"shard_id": i32::from(layer2_core::sandbox_shard_id(sandbox_id))}
            },
        )
        .await
        .unwrap();
    assert_eq!(routed.matched_count, 1);
    let mut config = WorkspaceWorkerConfig::new("workspace-cascade", DEPLOYMENT_ID);
    config.retry_delay = Duration::ZERO;
    let removals = Arc::new(Mutex::new(Vec::new()));
    let worker = WorkspaceWorker::new_recording_removals(
        WorkspaceWorkerDependencies {
            store: harness.store.clone(),
            adapter: harness.adapter.clone(),
        },
        config.clone(),
        removals.clone(),
    );
    let removing = harness
        .store
        .begin_workspace_removal(
            &harness.workspace.id,
            &harness.workspace.owner,
            rfc3339_at(SystemTime::now()),
        )
        .await
        .unwrap();
    assert_eq!(removing.status, WorkspaceStatus::Removing);
    assert!(worker
        .run_one(&harness.workspace.id, SystemTime::now())
        .await
        .unwrap());
    let admitted = fixture.scoped.lease(&fixture.agent.id).await;
    assert_eq!(admitted.op_kind, MajorOpKind::StopAgent);
    assert_eq!(admitted.phase, OpExecPhase::Executing);
    assert_eq!(
        harness
            .stored(&fixture.agent.id)
            .await
            .requested_stop_reason,
        Some(AgentStopReason::Owner)
    );
    fixture.assert_pending(&admitted).await;

    // Expire the Workspace while the child still holds its numbered Stop.
    // No physical removal target has been recorded at this point.
    let workspaces = fixture
        .scoped
        .database
        .collection::<mongodb::bson::Document>("workspaces");
    let workspace_filter = mongodb::bson::doc! {"_id": harness.workspace.id.as_str()};
    let old = workspaces
        .find_one(workspace_filter.clone())
        .await
        .unwrap()
        .unwrap();
    let old_lease = old.get_document("op_lease").unwrap();
    assert!(!old.contains_key("workspace_effect_target"));
    assert!(removals.lock().unwrap().is_empty());
    let expiry = workspaces
        .update_one(
            workspace_filter.clone(),
            mongodb::bson::doc! {"$set": {
                "op_lease.deadline_at_ms": 1_i64,
                "workspace_operation_claim.deadline_at_ms": 1_i64,
            }},
        )
        .await
        .unwrap();
    assert_eq!(expiry.matched_count, 1);

    fixture.finish_stop(&admitted).await;
    config.holder = "workspace-cascade-replacement".into();
    let worker = WorkspaceWorker::new_recording_removals(
        WorkspaceWorkerDependencies {
            store: harness.store.clone(),
            adapter: harness.adapter.clone(),
        },
        config,
        removals.clone(),
    );
    // Only the Workspace worker was replaced. Keep the Agent owner alive
    // while the original numbered Workspace claim expires.
    let next = super::settlement_fixture::run_next_removal_pass(&worker, &harness.workspace.id);
    tokio::pin!(next);
    loop {
        tokio::select! {
            result = &mut next => break result.unwrap(),
            _ = tokio::time::sleep(Duration::from_secs(1)) => {
                fixture.scoped.coordinator.maintain().await.unwrap();
            }
        }
    }
    let restarted = workspaces
        .find_one(workspace_filter)
        .await
        .unwrap()
        .unwrap();
    let renewed = restarted.get_document("op_lease").unwrap();
    assert_ne!(
        renewed.get_str("op_id").unwrap(),
        old_lease.get_str("op_id").unwrap()
    );
    assert!(renewed.get_i64("op_fence").unwrap() > old_lease.get_i64("op_fence").unwrap());
    assert!(removals.lock().unwrap().is_empty());
    assert_eq!(
        fixture.scoped.lease(&fixture.agent.id).await.op_kind,
        MajorOpKind::DeleteAgent
    );
    let candidate = fixture.scoped.candidate(&fixture.agent.id).await;
    assert_eq!(
        fixture.scoped.run(&candidate).await,
        ScheduleOutcome::Completed
    );
    fixture.assert_settled_once(AgentStatus::Deleted).await;
    refuse_unqualified_child_delete(&fixture, &worker, &removals).await;
    super::settlement_fixture::run_next_removal_pass(&worker, &harness.workspace.id)
        .await
        .unwrap();
    assert_eq!(removals.lock().unwrap().len(), 1);
    let log_after_first = harness
        .store
        .agent_log(&fixture.agent.id, 0, 100)
        .await
        .unwrap();

    let now = SystemTime::now();
    let repeated = harness
        .store
        .begin_workspace_removal(
            &harness.workspace.id,
            &harness.workspace.owner,
            rfc3339_at(now),
        )
        .await
        .unwrap();
    assert_eq!(repeated.status, WorkspaceStatus::Removed);
    assert!(!worker.run_one(&harness.workspace.id, now).await.unwrap());
    assert_eq!(removals.lock().unwrap().len(), 1);
    assert_eq!(
        harness
            .store
            .agent_log(&fixture.agent.id, 0, 100)
            .await
            .unwrap(),
        log_after_first
    );
    fixture.assert_settled_once(AgentStatus::Deleted).await;
    fixture.scoped.database.drop().await.unwrap();
}

async fn refuse_unqualified_child_delete(
    fixture: &SettlementFixture,
    worker: &WorkspaceWorker,
    removals: &Mutex<Vec<layer3_adapter::wire::v4::RemoveWorkspaceRequest>>,
) {
    use mongodb::bson::{doc, Document};

    let harness = &fixture.scoped.harness;
    let database = &fixture.scoped.database;
    let agents = database.collection::<Document>("agents");
    let sandboxes = database.collection::<Document>("sandboxes");
    let worktrees = database.collection::<Document>("worktrees");
    let filter = doc! {"_id": fixture.agent.id.as_str()};
    let parent = doc! {"_id": fixture.agent.sandbox_id.as_str()};
    let tombstones = |row: Document| row.get("pending_dir_tombstones").cloned();
    let tombstones_before = tombstones(sandboxes.find_one(parent.clone()).await.unwrap().unwrap());
    let original = fixture.scoped.row(&fixture.agent.id).await;
    let receipt = &original["agent_delete_finality"];
    let settlement = &original["agent_settled_operation"];
    let lease = original.get_document("op_lease").unwrap();
    let fence = lease.get_i64("op_fence").unwrap();
    for mutation in [
        doc! {"$unset": {"agent_delete_finality": ""}},
        doc! {
            "$set": {"op_lease": {"op_fence": fence}},
            "$unset": {"agent_delete_finality": "", "agent_settled_operation": ""},
        },
        doc! {"$set": {"agent_settled_operation.operation_id": "wrong-operation"}},
        doc! {"$set": {"agent_settled_operation.op_fence": 0_i64}},
        doc! {"$set": {"agent_settled_operation.observation_generation": 0_i64}},
        doc! {"$set": {"agent_delete_finality.receipt.rt_op_id": "wrong-purge-key"}},
        doc! {"$set": {"agent_delete_finality.receipt.slot": "agt_other_incarnation"}},
    ] {
        let corrupted = agents.update_one(filter.clone(), mutation).await.unwrap();
        assert_eq!(corrupted.matched_count, 1);
        assert_eq!(
            super::settlement_fixture::run_next_removal_pass(worker, &harness.workspace.id).await,
            Err(SandboxStoreError::Conflict)
        );
        let current = harness
            .store
            .get_workspace(&harness.workspace.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(current.status, WorkspaceStatus::Removing);
        assert!(current.removed_at.is_none());
        assert_eq!(
            tombstones(sandboxes.find_one(parent.clone()).await.unwrap().unwrap()),
            tombstones_before
        );
        assert!(removals.lock().unwrap().is_empty());
        let restored = agents
            .update_one(
                filter.clone(),
                doc! {"$set": {
                    "op_lease": lease,
                    "agent_delete_finality": receipt,
                    "agent_settled_operation": settlement,
                }},
            )
            .await
            .unwrap();
        assert_eq!(restored.matched_count, 1);
    }

    let tree_filter = doc! {"_id": fixture.agent.worktree_id.as_str()};
    let tree = worktrees
        .find_one(tree_filter.clone())
        .await
        .unwrap()
        .unwrap();
    let mut substitute = tree.clone();
    substitute.insert("_id", "wkt_same_path_substitute");
    substitute
        .get_document_mut("record")
        .unwrap()
        .insert("id", "wkt_same_path_substitute");
    for replacement in [None, Some(&substitute)] {
        worktrees.delete_one(tree_filter.clone()).await.unwrap();
        if let Some(row) = replacement {
            worktrees.insert_one(row).await.unwrap();
        }
        assert_eq!(
            super::settlement_fixture::run_next_removal_pass(worker, &harness.workspace.id).await,
            Err(SandboxStoreError::Conflict)
        );
        assert_eq!(fixture.scoped.row(&fixture.agent.id).await, original);
        assert_eq!(
            harness
                .store
                .get_workspace(&harness.workspace.id)
                .await
                .unwrap()
                .unwrap()
                .status,
            WorkspaceStatus::Removing
        );
        assert_eq!(
            tombstones(sandboxes.find_one(parent.clone()).await.unwrap().unwrap()),
            tombstones_before
        );
        assert!(removals.lock().unwrap().is_empty());
        if let Some(row) = replacement {
            let filter = doc! {"_id": &row["_id"]};
            assert_eq!(
                worktrees.find_one(filter.clone()).await.unwrap().as_ref(),
                Some(row)
            );
            assert_eq!(worktrees.delete_one(filter).await.unwrap().deleted_count, 1);
        }
        worktrees.insert_one(&tree).await.unwrap();
    }
}

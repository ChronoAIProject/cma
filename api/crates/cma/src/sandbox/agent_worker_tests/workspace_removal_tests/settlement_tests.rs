use super::settlement_fixture::{ProofTestBackend, StopFault};
use super::*;
use crate::sandbox::agent_worker::ScheduleOutcome;
use crate::sandbox::agent_worker_tests::cleanup_scheduling_tests::ScopedDeleteFixture;
use layer2_core::agent_ownership::AgentPlacementTarget;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::{
    AgentConversationMutation, AgentDeleteRequest, AgentStopRequest, SandboxMutationGuard,
};
use layer2_core::sandbox::AgentLogProjectionState;
use std::collections::VecDeque;

mod stop_dispatch_race;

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
        self.admit_owner_stop(at).await
    }

    async fn admit_owner_stop(&self, at: String) -> ActiveOpLease {
        let harness = &self.scoped.harness;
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
    use crate::sandbox::agent_process_proof::RestartObservation;
    use layer2_core::sandbox::{AgentRestartObservation, AgentServiceError};
    use mongodb::bson::{doc, Document};

    for (status, settle_stop) in [
        (WorkspaceStatus::Removing, true),
        (WorkspaceStatus::Ready, true),
        (WorkspaceStatus::Preparing, false),
        (WorkspaceStatus::Failed, false),
        (WorkspaceStatus::Removed, false),
    ] {
        let fixture = SettlementFixture::working_agent().await;
        let store = &fixture.scoped.harness.store;
        let agent = &fixture.agent;
        let admitted = if status == WorkspaceStatus::Removing {
            fixture.begin_stop().await
        } else {
            fixture.admit_owner_stop(layer2_core::now_rfc3339()).await
        };
        if !settle_stop {
            // Keep the projected query fields consistent with the aggregate.
            let workspaces = fixture.scoped.database.collection::<Document>("workspaces");
            let update = workspaces
                .update_one(
                    doc! {"_id": agent.workspace_id.as_str()},
                    doc! {"$set": {
                        "status": status.name(),
                        "record.status": status.name(),
                        "work_pending": status == WorkspaceStatus::Preparing,
                    }},
                )
                .await
                .unwrap();
            assert_eq!(update.matched_count, 1);
        }
        let mut workspace = store
            .get_workspace(&agent.workspace_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(workspace.status, status);
        if settle_stop {
            let stopped = fixture.finish_stop(&admitted).await;
            if status == WorkspaceStatus::Ready {
                let sandbox = store.get_sandbox(&agent.sandbox_id).await.unwrap().unwrap();
                let tree = store
                    .get_worktree(&agent.worktree_id)
                    .await
                    .unwrap()
                    .unwrap();
                let observation = RestartObservation {
                    store: store.clone(),
                };
                for restart_status in [
                    WorkspaceStatus::Ready,
                    WorkspaceStatus::Removing,
                    WorkspaceStatus::Preparing,
                    WorkspaceStatus::Failed,
                    WorkspaceStatus::Removed,
                ] {
                    workspace.status = restart_status;
                    let observed = observation
                        .prove_closed(&stopped, &sandbox, &workspace, &tree)
                        .await;
                    if restart_status == WorkspaceStatus::Ready {
                        let ready = observed.unwrap();
                        assert_eq!(ready.stop.operation_id, admitted.op_id);
                        assert_eq!(ready.stop.originating_fence, admitted.originating_fence());
                    } else {
                        assert!(
                            matches!(observed, Err(AgentServiceError::ControlConflict)),
                            "Restart admission for a {restart_status:?} Workspace"
                        );
                    }
                }
            }
        } else {
            fixture
                .faults
                .lock()
                .unwrap()
                .push_back(StopFault::ProviderUnavailable);
            let candidate = fixture.scoped.candidate(&agent.id).await;
            assert_eq!(fixture.scoped.run(&candidate).await, ScheduleOutcome::Idle);
            assert_eq!(
                fixture.faults.lock().unwrap().len(),
                1,
                "Stop dispatched for a {status:?} Workspace"
            );
            fixture.assert_pending(&admitted).await;
        }
        fixture.scoped.database.drop().await.unwrap();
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
        });
    let result = fixture.scoped.try_run(&candidate).await;
    client
        .database("admin")
        .run_command(doc! {
            "configureFailPoint": "failCommand", "mode": "off",
        })
        .await
        .unwrap();
    assert!(
        result.is_err(),
        "the publication attempt must report the aborted write"
    );
    assert!(fixture.faults.lock().unwrap().is_empty());
    fixture.assert_pending(&admitted).await;
    fixture.finish_stop(&admitted).await;
    fixture.scoped.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn workspace_removal_settles_active_turn_once_and_preserves_replay_after_deletion() {
    let fixture = SettlementFixture::working_agent().await;
    let harness = &fixture.scoped.harness;
    let admitted = fixture.begin_stop().await;
    let stopped = fixture.finish_stop(&admitted).await;
    harness
        .store
        .schedule_agent_delete(AgentDeleteRequest {
            target: AgentControlTarget::from(&stopped),
            requested_at: rfc3339_at(SystemTime::now()),
        })
        .await
        .unwrap();
    let candidate = fixture.scoped.candidate(&fixture.agent.id).await;
    assert_eq!(
        fixture.scoped.run(&candidate).await,
        ScheduleOutcome::Completed
    );
    fixture.assert_settled_once(AgentStatus::Deleted).await;
    let worker = workspace_worker(harness);
    assert!(worker
        .run_one(&harness.workspace.id, SystemTime::now())
        .await
        .unwrap());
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

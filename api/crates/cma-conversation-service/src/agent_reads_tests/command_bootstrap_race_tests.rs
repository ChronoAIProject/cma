use cma_core_store::agent_command_worker_store::AgentCommandWorkerStore as _;
use super::*;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::store::{SandboxAdmission, SandboxAdmissionName, SandboxAdmissionStore};

#[path = "command_bootstrap_retry_results_tests.rs"]
mod retry_results;

#[path = "queued_edit_retry_tests.rs"]
mod queued_edits;

#[path = "command_prepared_admission_tests.rs"]
mod prepared;

#[path = "command_delivery_refresh_tests.rs"]
mod delivery;

#[derive(Debug, Clone, Copy)]
enum Progress {
    Parent,
    Agent,
    ConversationOutput,
    ApprovalRequested,
    ConversationUsage,
    ConversationDelivery,
    ReplacedDelivery,
    TwoAgentRevisions,
    PreparedReady,
    ModelChange,
    Stop,
    Policy,
    EveryAttempt,
    SlowRefresh,
    SlowFirstPreparation,
    ChangedScope,
    ChangedCreation,
    ChangedWorkspaceProfile,
}

struct ProgressingAuthority {
    inner: Arc<Authority>,
    store: Arc<InMemorySandboxStore>,
    progress: Progress,
    calls: AtomicUsize,
}

#[async_trait]
impl AgentCommandAdmissionAuthority for ProgressingAuthority {
    async fn command_admission_authority(
        &self,
        context: &CallerContext,
        credential: &str,
        owner: &AgentOwner,
    ) -> Result<AgentAuthorizationRevision, CommandAuthorizationError> {
        let call = self.calls.fetch_add(1, Ordering::SeqCst);
        if call == 0 && matches!(self.progress, Progress::SlowFirstPreparation) {
            tokio::time::sleep(Duration::from_secs(14)).await;
        }
        if call > 0 && matches!(self.progress, Progress::SlowRefresh) {
            tokio::time::sleep(Duration::from_secs(16)).await;
        }
        if call > 0 && matches!(self.progress, Progress::ChangedScope) {
            return Ok(AgentAuthorizationRevision {
                replay_principal: None,
                authority_id: "replacement-custody".into(),
                policy_revision: 2,
                grant_revision: None,
            });
        }
        if call == 0
            || matches!(self.progress, Progress::EveryAttempt)
            || (call == 1 && matches!(self.progress, Progress::TwoAgentRevisions))
        {
            match self.progress {
                Progress::Agent
                | Progress::ConversationOutput
                | Progress::ApprovalRequested
                | Progress::TwoAgentRevisions
                | Progress::PreparedReady
                | Progress::ChangedCreation
                | Progress::Stop => {
                    let mut agent = self
                        .store
                        .get_agent(&AgentId("agent".into()))
                        .await
                        .unwrap()
                        .unwrap();
                    let revision = agent.revision;
                    agent.revision += 1;
                    if matches!(self.progress, Progress::ApprovalRequested) {
                        let entry = self
                            .store
                            .append_agent_log(
                                &agent.id,
                                NOW.into(),
                                AgentLogKind::StatusChanged {
                                    from: agent.status,
                                    to: AgentStatus::WaitingApproval,
                                },
                            )
                            .await
                            .unwrap();
                        agent.status = AgentStatus::WaitingApproval;
                        agent.conversation.last_seq = entry.seq;
                    }
                    if matches!(self.progress, Progress::ConversationOutput) {
                        let appended = self
                            .store
                            .append_agent_log(
                                &agent.id,
                                NOW.into(),
                                AgentLogKind::AgentMessage {
                                    content: "Output from the active turn".into(),
                                },
                            )
                            .await
                            .unwrap();
                        agent.conversation.last_seq = appended.seq;
                    }
                    if matches!(self.progress, Progress::Stop) {
                        agent.requested_stop_reason = Some(AgentStopReason::Owner);
                    }
                    if matches!(self.progress, Progress::ChangedCreation) {
                        agent.creation_fingerprint = "9".repeat(64);
                    }
                    if matches!(self.progress, Progress::PreparedReady) {
                        agent.status = AgentStatus::Ready;
                        agent.ready_at = Some(NOW.into());
                        agent.work.settle(NOW.into());
                        agent.conversation.conversation_id =
                            agent.work.warm_conversation_id.clone();
                        agent.conversation.runtime_generation = Some(1);
                    }
                    self.store.save_agent(revision, agent).await.unwrap();
                }
                Progress::ConversationUsage => {
                    let agent = self
                        .store
                        .get_agent(&AgentId("agent".into()))
                        .await
                        .unwrap()
                        .unwrap();
                    let result = layer2_core::sandbox::agent_operation_test_support::usage(
                        &agent,
                        &layer2_core::sandbox::AgentMessageAssembly::default(),
                        &layer3_adapter::ConversationUsage {
                            turn_id: "active-provider-turn".into(),
                            input_tokens: 200,
                            output_tokens: 30,
                            last_input_tokens: 200,
                            last_output_tokens: 30,
                            context_used: 230,
                            context_window: Some(1000),
                            counters_reset: false,
                        },
                        NOW,
                    )
                    .unwrap();
                    let layer2_core::sandbox::agent_operation_test_support::FoldedConversationUpdate::Changed(
                        change,
                    ) = result
                    else {
                        panic!("active usage must update the Agent");
                    };
                    for log in change.logs {
                        self.store
                            .append_agent_log(&agent.id, NOW.into(), log)
                            .await
                            .unwrap();
                    }
                    self.store
                        .save_agent(agent.revision, change.agent)
                        .await
                        .unwrap();
                }
                Progress::ConversationDelivery | Progress::ReplacedDelivery => {
                    delivery::observe_operation(&self.store, self.progress).await;
                }
                Progress::SlowFirstPreparation => {}
                Progress::ModelChange => prepared::complete_then_change_model(&self.store).await,
                Progress::Policy => {
                    share(&self.store, None).await;
                }
                Progress::Parent
                | Progress::EveryAttempt
                | Progress::SlowRefresh
                | Progress::ChangedScope
                | Progress::ChangedWorkspaceProfile => {
                    if matches!(self.progress, Progress::ChangedWorkspaceProfile) {
                        prepared::replace_workspace_profile(&self.store).await;
                    }
                    let mut parent = self
                        .store
                        .get_sandbox(&SandboxId("sandbox".into()))
                        .await
                        .unwrap()
                        .unwrap();
                    let revision = parent.revision;
                    parent.revision += 1;
                    parent.updated_at = "2026-09-05T00:00:01Z".into();
                    self.store.save_sandbox(revision, parent).await.unwrap();
                }
            }
        }
        self.inner
            .command_admission_authority(context, credential, owner)
            .await
    }
}

#[tokio::test]
async fn queued_message_refreshes_after_same_turn_requests_approval() {
    assert_message_refreshes_after_observation(Progress::ApprovalRequested, Some(1)).await;
}

#[tokio::test]
async fn guarded_message_rechecks_predecessor_after_known_abort() {
    for predecessor in [2, 3] {
        let (store, authority, mut agent) = retry_results::ordinary_fixture().await;
        let rev = agent.revision;
        for kind in [
            AgentLogKind::ConversationOpened {
                conversation_id: agent.conversation.conversation_id.clone().unwrap(),
                runtime_generation: 3,
            },
            AgentLogKind::TurnStarted {
                model: None,
                turn_sequence: 3,
                origin_key: Some("manual".into()),
            },
            AgentLogKind::OwnerMessage {
                content: "Original".into(),
            },
            AgentLogKind::TurnInterrupted { turn_sequence: 3 },
        ] {
            agent.conversation.last_seq = store
                .append_agent_log(&agent.id, NOW.into(), kind)
                .await
                .unwrap()
                .seq;
        }
        agent.revision += 1;
        store.save_agent(rev, agent).await.unwrap();
        let (service, progressing) = service(&store, authority, Progress::Agent);
        let mut request = submission("guarded-after-abort");
        let AgentCommand::Message { order, .. } = &mut request.command else {
            unreachable!()
        };
        *order = AgentInputOrder::AfterLatestTurn {
            turn_sequence: predecessor,
        };
        let result = service
            .admit(
                &context("owner"),
                "selected-credential",
                CommandSubmissionSource::Api,
                request,
            )
            .await;
        assert_eq!(progressing.calls.load(Ordering::SeqCst), 2);
        let work = store
            .command_work_page(&PageRequest::default())
            .await
            .unwrap();
        if predecessor == 3 {
            assert_eq!(result.unwrap().status, AgentResponseStatus::Queued);
            assert_eq!(work.items.len(), 1);
        } else {
            assert!(
                matches!(
                    result,
                    Err(CommandAdmissionError::Ledger(
                        CommandLedgerError::NotAdmissible
                    ))
                ),
                "{result:?}"
            );
            assert!(work.items.is_empty());
        }
    }
}

#[tokio::test]
async fn queued_message_refreshes_after_output_from_the_same_active_turn() {
    assert_message_refreshes_after_observation(Progress::ConversationOutput, Some(1)).await;
}

#[tokio::test]
async fn queued_message_refreshes_after_usage_from_the_same_active_turn() {
    assert_message_refreshes_after_observation(Progress::ConversationUsage, Some(1)).await;
}

#[tokio::test]
async fn first_message_refreshes_after_usage_on_the_same_idle_conversation() {
    assert_message_refreshes_after_observation(Progress::ConversationUsage, None).await;
}

async fn assert_message_refreshes_after_observation(progress: Progress, active_turn: Option<u64>) {
    let (store, authority) = observation_fixture(progress, active_turn).await;
    assert_observation_admission(store, authority, progress).await;
}

async fn observation_fixture(
    progress: Progress,
    active_turn: Option<u64>,
) -> (Arc<InMemorySandboxStore>, Arc<Authority>) {
    let (store, authority, mut agent) = retry_results::ordinary_fixture().await;
    if let Some(turn) = active_turn {
        let revision = agent.revision;
        agent.status = AgentStatus::Working;
        agent.conversation.active_turn = Some(turn);
        if matches!(
            progress,
            Progress::ConversationDelivery | Progress::ReplacedDelivery
        ) {
            agent.conversation.operation = Some(delivery::confirmed_operation(&agent, turn));
        }
        agent.revision += 1;
        store.save_agent(revision, agent).await.unwrap();
    }
    (store, authority)
}

async fn assert_observation_admission(
    store: Arc<InMemorySandboxStore>,
    authority: Arc<Authority>,
    progress: Progress,
) {
    let (service, progressing) = service(&store, authority, progress);
    let owner = context("owner");
    let request = submission("message-during-observation");
    let accepted = service
        .admit(
            &owner,
            "selected-credential",
            CommandSubmissionSource::Api,
            request.clone(),
        )
        .await
        .unwrap();
    assert_eq!(accepted.status, AgentResponseStatus::Queued);
    assert_eq!(progressing.calls.load(Ordering::SeqCst), 2);
    assert_eq!(
        service
            .lookup_admitted(
                &owner,
                "selected-credential",
                CommandSubmissionSource::Api,
                request
            )
            .await
            .unwrap(),
        Some(accepted)
    );
    assert_eq!(
        store
            .command_work_page(&PageRequest::default())
            .await
            .unwrap()
            .items
            .len(),
        1
    );
}

async fn bootstrap_fixture() -> (Arc<InMemorySandboxStore>, Arc<Authority>, Agent) {
    let store = Arc::new(InMemorySandboxStore::default());
    let authority = Arc::new(Authority::new());
    let mut agent = agent(
        "agent",
        "worktree",
        "workspace",
        "sandbox",
        "owner",
        AgentStatus::Starting,
    );
    let mut workspace = workspace("workspace", "sandbox", "owner");
    workspace.status = WorkspaceStatus::Preparing;
    workspace.origin = WorkspaceOrigin::SandboxProfile { index: 0 };
    workspace.resolved_commit = None;
    workspace.ready_at = None;
    workspace.work = WorkspaceWorkState::new(NOW.into());
    let mut parent = sandbox("sandbox", "owner");
    parent.status = SandboxStatus::Provisioning;
    parent.origin = SandboxOrigin::Lifecycle {
        operation_id: "bootstrap-race".into(),
    };
    parent.work = SandboxWorkState::settled(NOW.into());
    parent.hydrate_operation_lease(Some(fixture_lease(
        format!("create:{}", parent.id),
        MajorOpKind::ProvisionSandbox,
    )));
    parent.profile.content.workspace_profiles = vec![layer2_core::profiles::WorkspaceProfileRef::new(
        workspace.profile.id.clone(),
        workspace.profile.revision,
    )];
    parent.profile.digest = layer2_core::profiles::content_digest(&parent.profile.content).unwrap();
    store
        .admit_sandbox(
            SandboxAdmission::new(
                parent.clone(),
                SandboxAdmissionName::Exact(parent.name.clone()),
                8,
                NOW.into(),
            )
            .unwrap(),
        )
        .await
        .unwrap();
    store.create_workspace(workspace.clone()).await.unwrap();
    agent.origin = AgentOrigin::Lifecycle {
        operation_id: "bootstrap-race".into(),
    };
    agent.hydrate_operation_lease(Some(fixture_lease(
        format!("start:{}", agent.id),
        MajorOpKind::StartAgent,
    )));
    let mut worktree = worktree("worktree", "workspace", "sandbox", "agent", "owner");
    worktree.status = WorktreeStatus::Creating;
    worktree.base_commit.clear();
    insert_agent(&store, agent.clone(), worktree).await;
    assert_eq!(
        agent.bootstrap_lineage(&parent, &workspace),
        Some("bootstrap-race")
    );
    (store, authority, agent)
}

fn fixture_lease(id: String, kind: MajorOpKind) -> ActiveOpLease {
    ActiveOpLease::successor(
        None,
        id,
        kind,
        "fixture-member".into(),
        i64::try_from(layer2_core::seconds_from_rfc3339(NOW).unwrap()).unwrap() * 1000,
    )
    .unwrap()
}

fn service(
    store: &Arc<InMemorySandboxStore>,
    authority: Arc<Authority>,
    progress: Progress,
) -> (Arc<AgentCommandService>, Arc<ProgressingAuthority>) {
    let access = Arc::new(ResourceAccessService::new(store.clone(), authority.clone()));
    let authority = Arc::new(ProgressingAuthority {
        inner: authority,
        store: store.clone(),
        progress,
        calls: AtomicUsize::new(0),
    });
    (
        AgentCommandService::new(
            Arc::new(retry_results::RecordedReservations::with_stale_abort(
                store.clone(),
            )),
            access,
            authority.clone(),
        ),
        authority,
    )
}

#[tokio::test]
async fn bootstrap_revision_progress_during_authority_io_admits_once_without_dispatch() {
    for progress in [Progress::Parent, Progress::Agent] {
        let (store, authority, agent) = bootstrap_fixture().await;
        let before_log = store.agent_log(&agent.id, 0, 20).await.unwrap();
        let (service, authority) = service(&store, authority, progress);
        let accepted = service
            .admit(
                &context("owner"),
                "selected-credential",
                CommandSubmissionSource::UserInterface,
                submission("early-input"),
            )
            .await
            .unwrap();
        assert_eq!(authority.calls.load(Ordering::SeqCst), 2);
        assert_eq!(accepted.status, AgentResponseStatus::Queued);
        let record = store
            .get_command(&accepted.receipt.command_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(record.receipt.agent_order, 1);
        assert!(record.work.dispatch.is_none());
        assert_eq!(store.agent_log(&agent.id, 0, 20).await.unwrap(), before_log);
        assert_eq!(
            service
                .admit(
                    &context("owner"),
                    "selected-credential",
                    CommandSubmissionSource::UserInterface,
                    submission("early-input"),
                )
                .await
                .unwrap(),
            accepted
        );
        assert_eq!(
            store
                .command_work_page(&PageRequest::default())
                .await
                .unwrap()
                .items
                .len(),
            1
        );
    }
}

#[tokio::test]
async fn bootstrap_refresh_preserves_explicit_revision_and_refuses_stop_or_policy_change() {
    for (progress, explicit) in [
        (Progress::Parent, true),
        (Progress::Stop, false),
        (Progress::Policy, false),
        (Progress::ChangedCreation, false),
        (Progress::ChangedWorkspaceProfile, false),
    ] {
        let (store, authority, agent) = bootstrap_fixture().await;
        let (service, authority) = service(&store, authority, progress);
        let mut request = submission("closed-input");
        request.expected_agent_revision = explicit.then_some(agent.revision);
        let error = service
            .admit(
                &context("owner"),
                "selected-credential",
                CommandSubmissionSource::UserInterface,
                request,
            )
            .await
            .unwrap_err();
        match progress {
            Progress::Stop => assert!(matches!(
                error,
                CommandAdmissionError::Ledger(CommandLedgerError::NotAdmissible)
            )),
            Progress::Policy => assert!(matches!(
                error,
                CommandAdmissionError::Access(ResourceAccessError::Store(
                    ResourceAccessStoreError::Conflict
                ))
            )),
            _ => {
                let expected = if explicit {
                    CommandLedgerError::KnownAborted
                } else {
                    CommandLedgerError::Conflict
                };
                assert!(
                    matches!(error, CommandAdmissionError::Ledger(ref actual) if *actual == expected),
                    "{progress:?}: {error:?}"
                );
            }
        }
        assert_eq!(
            authority.calls.load(Ordering::SeqCst),
            if matches!(
                progress,
                Progress::Stop | Progress::ChangedCreation | Progress::ChangedWorkspaceProfile
            ) {
                2
            } else {
                1
            }
        );
        assert!(store
            .command_work_page(&PageRequest::default())
            .await
            .unwrap()
            .items
            .is_empty());
    }
}

#[tokio::test]
async fn bootstrap_refresh_stops_after_bounded_conflicts_without_a_receipt() {
    let (store, authority, _) = bootstrap_fixture().await;
    let (service, authority) = service(&store, authority, Progress::EveryAttempt);
    assert!(matches!(
        service
            .admit(
                &context("owner"),
                "selected-credential",
                CommandSubmissionSource::UserInterface,
                submission("contended-input"),
            )
            .await,
        Err(CommandAdmissionError::Ledger(
            CommandLedgerError::KnownAborted
        ))
    ));
    assert_eq!(authority.calls.load(Ordering::SeqCst), 3);
    assert!(store
        .command_work_page(&PageRequest::default())
        .await
        .unwrap()
        .items
        .is_empty());
}

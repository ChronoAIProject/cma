use super::*;

#[path = "d5_manual_startup_tests.rs"]
mod d5_manual_startup_tests;

use mongodb::bson::doc;
use mongodb::Client;

pub(in crate::sandbox) use super::sdk_conformance_tests::command_worker_for_retained_startup;
use crate::store::MongoSandboxStore;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn scoped_startup_registers_after_workspace_setup() {
    use mongodb::event::{command::CommandEvent, EventHandler};
    use std::sync::OnceLock;

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let mut options = mongodb::options::ClientOptions::parse(uri).await.unwrap();
    let first_insert = Arc::new(OnceLock::new());
    let observed = first_insert.clone();
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        if let CommandEvent::Started(event) = event {
            if let Ok(collection @ ("workspaces" | "cma_agent_manager_members")) =
                event.command.get_str("insert")
            {
                observed.get_or_init(|| collection.to_owned());
            }
        }
    }));
    let fixture = scoped_startup::Fixture::new(Client::with_options(options).unwrap()).await;
    assert_eq!(first_insert.get().map(String::as_str), Some("workspaces"));
    assert!(fixture.coordinator.is_ready());
    fixture.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a failpoint-enabled replica set"]
async fn first_message_write_conflicts_retry_without_retaining_eighteen_minute_lease() {
    super::startup_scheduling_tests::first_message_write_conflicts_retry_without_retaining_eighteen_minute_lease().await;
}

#[derive(Clone, Copy, Debug)]
pub(super) enum StartupControl {
    Stop,
    Delete,
}

impl StartupControl {
    pub(super) async fn admit(self, fixture: &scoped_startup::Fixture, agent: &Agent) {
        use layer2_core::sandbox::store::{
            AgentControlStoreError, AgentControlTarget, AgentDeleteRequest, AgentStopRequest,
        };

        let store = &fixture.harness.store;
        let stopping = store
            .schedule_agent_stop(AgentStopRequest {
                target: AgentControlTarget::from(agent),
                reason: AgentStopReason::Owner,
                requested_at: rfc3339_at(SystemTime::now()),
            })
            .await
            .unwrap()
            .into_agent();
        assert_eq!(stopping.status, AgentStatus::Stopping);
        assert!(stopping.operation_fence() > agent.operation_fence());
        if matches!(self, Self::Delete) {
            // Delete waits for the unfinished Stop, which alone preempts the operation.
            assert_eq!(
                store
                    .schedule_agent_delete(AgentDeleteRequest {
                        target: AgentControlTarget::from(&stopping),
                        requested_at: rfc3339_at(SystemTime::now()),
                    })
                    .await,
                Err(AgentControlStoreError::StatusConflict {
                    status: AgentStatus::Stopping
                })
            );
            assert_eq!(fixture.stored(&stopping.id).await, stopping);
        }
    }
}

pub(in crate::sandbox) mod scoped_startup {
    use super::*;
    use crate::agent_manager::shard_router::{DispatchFixture, DispatchRouting};
    use crate::sandbox::agent_worker::support::effects::{
        AgentOperationClaim, AgentPurgePlan, ScopedAgentControls, ScopedAgentOperations,
    };
    use crate::sandbox::agent_worker::support::lifecycle_failure::{
        AgentStartupWriteCustody, AgentStartupWrites,
    };
    use crate::sandbox::agent_worker::ScheduleOutcome;
    use crate::sandbox::lifecycle_failure::{LifecycleAttempt, LifecycleTaskFailure, Phase};
    use crate::sandbox::worker::fenced_timeout::{
        Confirmed, ExecError, OperationContext, Outcome, RollbackCause,
    };
    use crate::store::agent_ownership::MongoAgentOwnership;
    use layer2_core::agent_ownership::{
        AgentPlacementTarget, Authority, Member, OwnershipCoordinator, ScopedCandidate, WorkScope,
        PROTOCOL_VERSION,
    };
    use layer2_core::sandbox::lifecycle::ActiveOpLease;
    use layer2_core::sandbox::store::{AgentStartupClaim, SandboxStoreError};
    use mongodb::bson::Document;
    use std::collections::BTreeSet;

    const MEMBER: &str = "fixture-member";

    pub(in crate::sandbox::agent_worker_tests) struct StartupOnly;

    #[async_trait::async_trait]
    impl ScopedAgentControls for StartupOnly {
        async fn due_control_in(
            &self,
            _: &WorkScope<'_>,
            _: SystemTime,
            _: u16,
            _: &BTreeSet<AgentId>,
        ) -> Result<Vec<ScopedCandidate<AgentId>>, SandboxStoreError> {
            Ok(Vec::new())
        }

        async fn claim_control_in(
            &self,
            _: &WorkScope<'_>,
            _: &ScopedCandidate<AgentId>,
            _: SystemTime,
            _: Option<u64>,
        ) -> Result<Option<AgentOperationClaim>, SandboxStoreError> {
            // A waiting startup can reach control lookup without owning control work.
            Ok(None)
        }

        async fn confirm_claim(
            &self,
            _: &AgentOperationClaim,
        ) -> Result<Confirmed<()>, SandboxStoreError> {
            panic!("startup qualification has no control operation")
        }

        async fn run_control(&self, _: &AgentOperationClaim) -> Result<Outcome, ExecError> {
            panic!("startup qualification has no control operation")
        }
    }

    #[async_trait::async_trait]
    impl AgentStartupWriteCustody for StartupOnly {
        async fn reserve_startup_purge(
            &self,
            _: &AgentStartupClaim,
            _: &OperationContext,
            _: &(dyn Fn() -> bool + Sync),
        ) -> Result<Option<AgentPurgePlan>, SandboxStoreError> {
            panic!("startup qualification must preserve the original runtime session")
        }

        async fn publish_open_notice(
            &self,
            _: &AgentStartupClaim,
            _: &OperationContext,
            _: layer3_adapter::wire::v4::OpenAgentSignInNotice,
            _: &(dyn Fn() -> bool + Sync),
        ) -> Result<Confirmed<()>, SandboxStoreError> {
            panic!("the general startup fixture does not advertise a sign-in challenge")
        }

        async fn schedule_startup_hold(
            &self,
            _: &AgentStartupClaim,
            _: &OperationContext,
            _: i64,
            _: &(dyn Fn() -> bool + Sync),
        ) -> Result<Confirmed<()>, SandboxStoreError> {
            panic!("startup qualification must complete without a runtime hold")
        }

        async fn publish_failed_startup(
            &self,
            _: &AgentStartupClaim,
            _: &OperationContext,
            _: &crate::store::startup_open::StartupRollbackProof,
            _: RollbackCause,
            _: &(dyn Fn() -> bool + Sync),
        ) -> Result<Confirmed<()>, SandboxStoreError> {
            panic!("startup qualification must preserve the original startup")
        }
    }

    pub(in crate::sandbox) struct Fixture {
        pub(in crate::sandbox::agent_worker_tests) harness: Harness<MongoSandboxStore>,
        pub database: mongodb::Database,
        pub wake: tokio::sync::broadcast::Receiver<AgentId>,
        routing: DispatchRouting,
        pub coordinator: Arc<OwnershipCoordinator>,
    }

    impl Fixture {
        pub async fn new(client: Client) -> Self {
            Self::with_segment_adoption(client, false).await
        }

        pub async fn with_segment_adoption(client: Client, enabled: bool) -> Self {
            Self::with_parent_wake(client, enabled, false).await
        }

        pub(in crate::sandbox::agent_worker_tests) async fn with_parent_wake(
            client: Client,
            segment_adoption: bool,
            parent_wake: bool,
        ) -> Self {
            Self::with_skills(
                client,
                segment_adoption,
                parent_wake,
                Arc::new(EmptyAgentSkillResolver),
            )
            .await
        }

        pub(in crate::sandbox::agent_worker_tests) async fn with_skills(
            client: Client,
            segment_adoption: bool,
            parent_wake: bool,
            skills: Arc<dyn AgentSkillResolver>,
        ) -> Self {
            Self::with_config(client, segment_adoption, parent_wake, skills, |config| {
                config
            })
            .await
        }

        pub(in crate::sandbox::agent_worker_tests) async fn with_config(
            client: Client,
            segment_adoption: bool,
            parent_wake: bool,
            skills: Arc<dyn AgentSkillResolver>,
            configure: impl FnOnce(AgentWorkerConfig) -> AgentWorkerConfig,
        ) -> Self {
            let name = format!("cma_scoped_startup_{}", uuid::Uuid::new_v4().simple());
            let database = client.database(&name);
            let ownership = Arc::new(MongoAgentOwnership::open(&client, &name).await.unwrap());
            let coordinator = OwnershipCoordinator::prepare(
                ownership.clone(),
                Member {
                    instance_id: MEMBER.into(),
                    protocol: PROTOCOL_VERSION,
                    relay_address: "http://startup-qualification.invalid".into(),
                    expires_at_ms: 0,
                    draining: false,
                    owned_agents: 0,
                    max_owned_agents: 8,
                },
            );
            let store = Arc::new(
                MongoSandboxStore::open(&client, &name)
                    .await
                    .unwrap()
                    .enable_agent_ownership(MEMBER.into())
                    .await
                    .unwrap()
                    .with_segment_adoption_enabled(segment_adoption),
            );
            let mut harness =
                Harness::with_store_services_home(store.clone(), skills.clone(), 2, None, true)
                    .await;
            harness.backend.record_receiver_observations();
            harness.now = SystemTime::now();
            let (notify, wake) = tokio::sync::broadcast::channel(8);
            let mut config = AgentWorkerConfig::new(MEMBER, DEPLOYMENT_ID)
                .with_ownership(Some(coordinator.clone()))
                .with_command_wake(notify);
            if parent_wake {
                config = config.with_parent_readiness(store.agent_parent_ready.clone());
            }
            let config = configure(config);
            if config.lazy_idle_attachments.is_some() {
                // The harness worker already filled the original registry's
                // connection-loss slot. Install the on-demand handler once.
                harness.registry = Arc::new(LiveAgentRegistry::default());
            }
            harness.registry.install_ownership(coordinator.clone());
            harness.worker = AgentWorker::new(
                AgentWorkerDependencies {
                    store: store.clone(),
                    adapter: harness.adapter.clone(),
                    skills,
                    registry: harness.registry.clone(),
                    updates: harness.updates.clone(),
                    operations: AgentOperationService::new(store.clone(), harness.registry.clone()),
                },
                config,
            );
            harness
                .worker
                .install_scoped_operations(
                    ScopedAgentOperations {
                        controls: Arc::new(StartupOnly),
                        connections: harness.worker.scoped_connections(store),
                    },
                    AgentStartupWrites::new(
                        client,
                        database.collection("agents"),
                        Arc::new(StartupOnly),
                        ownership,
                    ),
                    layer3_adapter::codex::CodexConfig::default(),
                )
                .unwrap();
            coordinator.activate().await.unwrap();
            Self {
                harness,
                database,
                wake,
                routing: DispatchRouting::fixture(),
                coordinator,
            }
        }

        pub async fn admitted_lease(&self, id: &AgentId) -> ActiveOpLease {
            let row = self
                .database
                .collection::<Document>("agents")
                .find_one(doc! {"_id": id.as_str()})
                .await
                .unwrap()
                .unwrap();
            mongodb::bson::deserialize_from_document(row.get_document("op_lease").unwrap().clone())
                .unwrap()
        }

        pub async fn admit(&self, key: &str, first_message: Option<&str>) -> Agent {
            self.harness
                .admit_with_first_message(key, Vec::new(), first_message)
                .await
        }

        pub async fn stored(&self, id: &AgentId) -> Agent {
            self.harness.stored(id).await
        }

        pub fn pause_open_reply(
            &self,
            effect_key: &str,
        ) -> (
            tokio::sync::oneshot::Receiver<()>,
            tokio::sync::oneshot::Sender<()>,
        ) {
            self.harness
                .backend
                .pause_open_agent_complete_reply(&self.harness.runtime, effect_key)
        }

        pub async fn runtime_snapshot(&self) -> layer3_adapter::hosted::InMemoryRuntimeSnapshot {
            self.harness
                .backend
                .snapshot(&self.harness.runtime)
                .await
                .unwrap()
        }

        pub(in crate::sandbox) async fn runtime_status_calls(&self) -> usize {
            self.harness
                .backend
                .requests()
                .await
                .iter()
                .filter(|(handle, request)| {
                    handle == &self.harness.runtime
                        && matches!(
                            request,
                            layer3_adapter::wire::RequestFrame::RuntimeStatus(_)
                        )
                })
                .count()
        }

        pub(in crate::sandbox) fn open_calls(&self) -> usize {
            self.harness
                .backend
                .open_agent_complete_observations()
                .len()
        }

        pub(in crate::sandbox) fn detach(&self, authority: &Authority) {
            self.harness.registry.detach_owner(&authority.token);
        }

        pub(in crate::sandbox) fn is_attached(&self, target: &LiveAgentTarget) -> bool {
            self.harness.registry.target_is_attached(target)
        }

        pub(in crate::sandbox) fn store(&self) -> &MongoSandboxStore {
            self.harness.store.as_ref()
        }

        pub async fn run_startup(&self, id: &AgentId) -> ScheduleOutcome {
            self.run_startup_if_due(id)
                .await
                .expect("expected due Agent startup")
        }

        pub async fn run_startup_if_due(&self, id: &AgentId) -> Option<ScheduleOutcome> {
            self.try_run_startup_if_due(id).await.unwrap()
        }

        pub async fn try_run_startup_if_due(
            &self,
            id: &AgentId,
        ) -> Result<Option<ScheduleOutcome>, LifecycleTaskFailure> {
            let now = SystemTime::now();
            let placement = self.routing.snapshot(tokio::time::Instant::now()).unwrap();
            let scope = placement.work_scope().unwrap();
            let due = self
                .harness
                .worker
                .due_work_in(now, 8, &scope)
                .await
                .unwrap();
            let Some(candidate) = due.iter().find(|candidate| &candidate.id == id) else {
                return Ok(None);
            };
            self.harness
                .worker
                .run_scheduled_outcome_in(
                    candidate,
                    now,
                    &LifecycleAttempt::new(Phase::Execution, Some(id)),
                    &self.routing,
                )
                .await
                .map(Some)
        }

        pub async fn command(&self, agent: &Agent) -> Option<Document> {
            let commands = self.database.collection::<Document>("agent_commands");
            let filter = doc! {"agent_id": agent.id.as_str()};
            assert!(commands.count_documents(filter.clone()).await.unwrap() <= 1);
            commands.find_one(filter).await.unwrap()
        }

        pub async fn authority(&self, agent: &Agent) -> Arc<Authority> {
            self.coordinator
                .acquire_target(&AgentPlacementTarget {
                    agent_id: agent.id.clone(),
                    sandbox_id: agent.sandbox_id.clone(),
                })
                .await
                .unwrap()
                .unwrap()
        }

        pub async fn reconcile_connections(&self) -> usize {
            let placement = self.routing.snapshot(tokio::time::Instant::now()).unwrap();
            let scope = placement.work_scope().unwrap();
            self.harness
                .worker
                .reconcile_connections_in(SystemTime::now(), &scope)
                .await
                .unwrap()
        }
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn c3_first_prompt_commits_with_ready() {
    use crate::store::transaction_terminal::box_future;
    box_future(
        super::startup_cases::startup_is_isolated_receipted_published_and_records_runtime_updates,
    )
    .await;
    box_future(super::create_completion_tests::ordinary_completion_is_after_ready_has_open_phases_and_does_not_repeat).await;
    box_future(super::create_completion_tests::first_prompt_commits_with_ready).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn c3f_ready_commit_loss_does_not_resend_first_command() {
    use crate::store::transaction_terminal::box_future;
    box_future(|| super::first_message_publication_tests::ready_commit_reply_loss(false)).await;
    box_future(super::first_message_publication_tests::unconfirmed_ready_stays_in_recovery).await;
    box_future(super::first_message_publication_tests::preempt_ready_replay).await;
    box_future(
        super::first_message_cases::crash_before_first_prompt_write_keeps_the_original_binding,
    )
    .await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn startup_hold_retries_keep_starting_and_cleanup_work_pending_across_worker_takeover() {
    super::startup_hold_tests::startup_hold_retries_keep_starting_and_cleanup_work_pending_across_worker_takeover().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn selected_full_legacy_history_publishes_the_confirmed_open() {
    super::create_completion_tests::selected_full_legacy_history_publishes_the_confirmed_open()
        .await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn completed_open_cannot_publish_after_parent_or_lease_custody_changes() {
    super::startup_publication_tests::completed_open_cannot_publish_after_parent_or_lease_custody_changes().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn late_first_prompt_survives_held_open_and_dispatches_once_after_retry() {
    super::first_message_cases::late_first_prompt_survives_held_open_and_dispatches_once_after_retry().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn first_prompt_attached_during_ready_reattachment_preserves_one_native_identity_and_prompt()
{
    super::create_completion_tests::first_prompt_during_ready_reattachment().await;
}

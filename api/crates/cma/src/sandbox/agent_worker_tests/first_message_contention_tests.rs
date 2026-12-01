use super::*;

use mongodb::bson::doc;
use mongodb::options::ClientOptions;
use mongodb::Client;

use crate::store::MongoSandboxStore;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a failpoint-enabled replica set"]
async fn first_message_write_conflicts_retry_without_retaining_eighteen_minute_lease() {
    use layer2_core::ids::AgentCommandId;
    use layer2_core::sandbox::agent_io::{AgentCommandStore, CommandLedgerError};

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

#[derive(Clone, Copy, Debug)]
pub(super) enum StartupControl {
    Stop,
    Delete,
}

impl StartupControl {
    pub(super) async fn admit(self, fixture: &scoped_startup::Fixture, agent: &Agent) {
        use layer2_core::sandbox::store::{
            AgentControlTarget, AgentDeleteRequest, AgentStopRequest,
        };

        let target = AgentControlTarget::from(agent);
        let requested_at = rfc3339_at(SystemTime::now());
        match self {
            Self::Stop => fixture
                .harness
                .store
                .schedule_agent_stop(AgentStopRequest {
                    target,
                    reason: AgentStopReason::Owner,
                    requested_at,
                })
                .await
                .unwrap(),
            Self::Delete => fixture
                .harness
                .store
                .schedule_agent_delete(AgentDeleteRequest {
                    target,
                    requested_at,
                })
                .await
                .unwrap(),
        };
    }
}

pub(in crate::sandbox) mod scoped_startup {
    use super::*;
    use crate::agent_manager::shard_router::DispatchRouting;
    use crate::sandbox::agent_worker::support::effects::{
        AgentOperationClaim, AgentPurgePlan, ScopedAgentControls, ScopedAgentOperations,
    };
    use crate::sandbox::agent_worker::support::lifecycle_failure::{
        AgentStartupWriteCustody, AgentStartupWrites,
    };
    use crate::sandbox::agent_worker::ScheduleOutcome;
    use crate::sandbox::lifecycle_failure::{LifecycleAttempt, LifecycleTaskFailure, Phase};
    use crate::sandbox::worker::fenced_timeout::{
        Confirmed, ExecError, OperationContext, Outcome, QuiescenceProof, RollbackCause,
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

    struct StartupOnly;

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
            _: &QuiescenceProof,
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
            let name = format!("cma_scoped_startup_{}", uuid::Uuid::new_v4().simple());
            let database = client.database(&name);
            let ownership = Arc::new(MongoAgentOwnership::open(&client, &name).await.unwrap());
            let coordinator = OwnershipCoordinator::register(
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
            )
            .await
            .unwrap();
            let store = Arc::new(
                MongoSandboxStore::open(&client, &name)
                    .await
                    .unwrap()
                    .enable_agent_ownership(MEMBER.into())
                    .await
                    .unwrap()
                    .with_segment_adoption_enabled(segment_adoption),
            );
            let skills: Arc<dyn AgentSkillResolver> = Arc::new(EmptyAgentSkillResolver);
            let mut harness =
                Harness::with_store_services_home(store.clone(), skills.clone(), 2, None, true)
                    .await;
            harness.registry.install_ownership(coordinator.clone());
            harness.backend.record_receiver_observations();
            harness.now = SystemTime::now();
            let (notify, wake) = tokio::sync::broadcast::channel(8);
            let mut config = AgentWorkerConfig::new(MEMBER, DEPLOYMENT_ID)
                .with_ownership(Some(coordinator.clone()))
                .with_command_wake(notify);
            if parent_wake {
                config = config.with_parent_readiness(store.agent_parent_ready.clone());
            }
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
    use super::first_message_publication_tests::startup_hold;
    use layer2_core::sandbox::agent_io::{AgentCommandWorkerStore, CommandClaimRequest};

    super::startup_cases::startup_is_isolated_receipted_published_and_records_runtime_updates()
        .await;
    super::create_completion_tests::ordinary_completion_is_after_ready_has_open_phases_and_does_not_repeat().await;

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set");
    for first in [Some("Original startup prompt"), None] {
        let mut fixture =
            scoped_startup::Fixture::new(Client::with_uri_str(&uri).await.unwrap()).await;
        super::first_message_cases::enable_startup_budget(&fixture.database).await;
        let agent = fixture.admit("atomic-ready", first).await;
        let lease = fixture.admitted_lease(&agent.id).await;
        let key = lease
            .effect_keys(agent.id.as_str())
            .supervisor_operation_key("open_agent_complete");
        let (settled, release) = fixture.pause_open_reply(key.as_str());
        let before = fixture.command(&agent).await;
        let hold = startup_hold(&fixture, &agent).await;
        assert_eq!(hold.is_some(), first.is_some());
        assert_eq!(
            before
                .as_ref()
                .map(|command| command.get_str("status").unwrap()),
            first.map(|_| "pending_startup")
        );
        let attempt = fixture.run_startup(&agent.id);
        let outcome = tokio::time::timeout(Duration::from_secs(10), async {
            tokio::pin!(attempt);
            tokio::select! {
                settled = settled => settled.expect("receiver must settle Open first"),
                finished = &mut attempt => panic!("startup completed before Open reply release: {finished:?}"),
            }
            let starting = fixture.stored(&agent.id).await;
            assert_eq!(starting.status, AgentStatus::Starting);
            assert!(starting.conversation.conversation_id.is_none());
            let now = SystemTime::now();
            let authority = fixture.authority(&agent).await;
            assert!(authority.run(fixture.harness.store.claim_next_command(CommandClaimRequest {
                agent_id: agent.id.clone(),
                holder: "held-command-worker".into(),
                now: rfc3339_at(now),
                expires_at: rfc3339_at(now + Duration::from_secs(5)),
            })).await.unwrap().unwrap().is_none());
            release.send(()).unwrap();
            attempt.await
        }).await.expect("bounded Open publication");
        assert!(matches!(
            outcome,
            super::super::agent_worker::ScheduleOutcome::Completed
        ));
        let ready = fixture.stored(&agent.id).await;
        assert_eq!(ready.status, AgentStatus::Ready);
        let snapshot = fixture.runtime_snapshot().await;
        let slot = layer3_adapter::AgentSlot::new(agent.id.as_str());
        assert_eq!(snapshot.agents.len(), 1);
        let conversation = snapshot.agents[&slot].to_string();
        assert_eq!(
            ready.conversation.conversation_id.as_deref(),
            Some(conversation.as_str())
        );
        let after = fixture.command(&agent).await;
        assert_eq!(startup_hold(&fixture, &agent).await, hold);
        if let Some(before) = before {
            let after = after.expect("original command survives Ready publication");
            assert_eq!(after.get("_id"), before.get("_id"));
            assert_eq!(after.get_str("status").unwrap(), "queued");
            assert_eq!(
                after.get_i64("startup_release_fence").unwrap(),
                lease.op_fence as i64
            );
            assert_eq!(fixture.wake.try_recv().unwrap(), agent.id);
        } else {
            assert!(after.is_none());
        }
        assert!(matches!(
            fixture.wake.try_recv(),
            Err(tokio::sync::broadcast::error::TryRecvError::Empty)
        ));
        fixture.database.drop().await.unwrap();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn c3f_ready_commit_loss_does_not_resend_first_command() {
    super::first_message_publication_tests::ready_commit_reply_loss(false).await;
    super::first_message_publication_tests::unconfirmed_ready_stays_in_recovery().await;
    super::first_message_publication_tests::preempt_ready_replay().await;
    super::first_message_cases::crash_before_first_prompt_write_keeps_the_original_binding().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn startup_hold_retries_keep_starting_and_cleanup_work_pending_across_worker_takeover() {
    super::startup_hold_tests::startup_hold_retries_keep_starting_and_cleanup_work_pending_across_worker_takeover().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn selected_full_legacy_history_publishes_the_confirmed_open() {
    use futures_util::TryStreamExt;
    use mongodb::bson::{doc, Document};

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set");
    let client = Client::with_uri_str(&uri).await.unwrap();
    let fixture = scoped_startup::Fixture::with_segment_adoption(client.clone(), true).await;
    let agent = fixture
        .harness
        .admit_with_first_message("full-ready-history", Vec::new(), Some("Original prompt"))
        .await;
    let lease = fixture.admitted_lease(&agent.id).await;
    let original = fixture.command(&agent).await.unwrap();
    let full = crate::store::fill_agent_capacity_to_fixture(
        &fixture.harness.store,
        agent,
        Some(10_000),
        None,
    )
    .await;
    crate::store::native_prepared::tests::open_ready_fixture::adoption_policy(
        &client,
        fixture.database.name(),
        full.id.as_str(),
        0,
        true,
    )
    .await;
    let logs = fixture.database.collection::<Document>("agent_log");
    let filter = doc! {"agent_id": full.id.as_str(), "seq": {"$lte": 10_000_i64}};
    let prefix: Vec<_> = logs
        .find(filter.clone())
        .sort(doc! {"seq": 1})
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap();

    assert!(matches!(
        fixture.run_startup(&full.id).await,
        super::super::agent_worker::ScheduleOutcome::Completed
    ));
    let ready = fixture.harness.stored(&full.id).await;
    assert_eq!(ready.status, AgentStatus::Ready);
    assert_eq!(ready.conversation.last_seq, full.conversation.last_seq + 2);
    assert_eq!(
        ready.conversation.first_message,
        full.conversation.first_message
    );
    let snapshot = fixture
        .harness
        .backend
        .snapshot(&fixture.harness.runtime)
        .await
        .unwrap();
    assert_eq!(snapshot.agents.len(), 1);
    let slot = layer3_adapter::AgentSlot::new(full.id.as_str());
    let conversation = snapshot.agents[&slot].to_string();
    assert_eq!(
        ready.conversation.conversation_id.as_deref(),
        Some(conversation.as_str())
    );
    let command = fixture.command(&ready).await.unwrap();
    assert_eq!(command.get("_id"), original.get("_id"));
    assert_eq!(command.get_str("status").unwrap(), "queued");
    assert_eq!(
        command.get_i64("startup_release_fence").unwrap(),
        lease.op_fence as i64
    );
    let retained: Vec<Document> = logs
        .find(filter)
        .sort(doc! {"seq": 1})
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap();
    assert_eq!(retained, prefix);
    let head = fixture
        .database
        .collection::<Document>("agent_log_heads")
        .find_one(doc! {"agent_id": full.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(head.get_i64("active_start_seq").unwrap(), 10_001);
    assert_eq!(head.get_i64("active_count").unwrap(), 2);
    fixture.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn completed_open_cannot_publish_after_parent_or_lease_custody_changes() {
    use mongodb::bson::{doc, Document};

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set");
    for change in [
        "parent-retire",
        "parent-pause",
        "runtime",
        "holder",
        "fence",
        "expiry",
    ] {
        let fixture = scoped_startup::Fixture::new(Client::with_uri_str(&uri).await.unwrap()).await;
        let agent = fixture
            .harness
            .admit_with_first_message(
                "stale-open-witness",
                Vec::new(),
                Some("Retain original input"),
            )
            .await;
        let command = fixture.command(&agent).await.unwrap();
        let lease = fixture.admitted_lease(&agent.id).await;
        let key = lease
            .effect_keys(agent.id.as_str())
            .supervisor_operation_key("open_agent_complete");
        let (settled, release) = fixture
            .harness
            .backend
            .pause_open_agent_complete_reply(&fixture.harness.runtime, key.as_str());
        tokio::time::timeout(Duration::from_secs(10), async {
            let startup = fixture.try_run_startup_if_due(&agent.id);
            tokio::pin!(startup);
            tokio::select! {
                settled = settled => settled.expect("native Open must complete"),
                finished = &mut startup => panic!("startup returned before Open reply: {finished:?}"),
            }
            // Simulate a competing write at the persistence boundary while the
            // exact Open receipt is held off the wire.
            let (collection, filter, changes) = match change {
                "parent-retire" => (
                    "sandboxes",
                    doc! {"_id": agent.sandbox_id.as_str()},
                    doc! {"status": "retiring", "record.status": "retiring"},
                ),
                "parent-pause" => (
                    "sandboxes",
                    doc! {"_id": agent.sandbox_id.as_str()},
                    doc! {"status": "pausing", "record.status": "pausing"},
                ),
                "runtime" => (
                    "sandboxes",
                    doc! {"_id": agent.sandbox_id.as_str()},
                    doc! {"record.runtime.runtime_id": "replacement-runtime"},
                ),
                "holder" => (
                    "agents",
                    doc! {"_id": agent.id.as_str(), "op_lease.op_id": &lease.op_id},
                    doc! {"op_lease.owner_member": "successor-manager"},
                ),
                "fence" => (
                    "agents",
                    doc! {"_id": agent.id.as_str(), "op_lease.op_id": &lease.op_id},
                    doc! {"op_lease.op_fence": i64::try_from(lease.op_fence + 1).unwrap()},
                ),
                "expiry" => (
                    "agents",
                    doc! {"_id": agent.id.as_str(), "op_lease.op_id": &lease.op_id},
                    doc! {"op_lease.lease_until_ms": 0_i64},
                ),
                _ => unreachable!(),
            };
            assert_eq!(
                fixture
                    .database
                    .collection::<Document>(collection)
                    .update_one(filter, doc! {"$set": changes})
                    .await
                    .unwrap()
                    .matched_count,
                1
            );
            release.send(()).unwrap();
            let result = startup.await;
            assert!(
                !matches!(result, Ok(Some(super::super::agent_worker::ScheduleOutcome::Completed))),
                "{change}: stale Open published Ready"
            );
        }).await.expect("bounded startup guard");
        let stored = fixture.harness.stored(&agent.id).await;
        assert_eq!(stored.status, AgentStatus::Starting, "{change}");
        assert!(stored.conversation.conversation_id.is_none(), "{change}");
        assert_eq!(fixture.command(&agent).await.unwrap(), command, "{change}");
        assert!(fixture.wake.is_empty(), "{change}");
        assert!(
            fixture.harness.backend.prompt_acceptances().is_empty(),
            "{change}"
        );
        assert_eq!(
            fixture
                .harness
                .backend
                .snapshot(&fixture.harness.runtime)
                .await
                .unwrap()
                .agents
                .len(),
            1,
            "{change}"
        );
        fixture.database.drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn late_first_prompt_survives_held_open_and_dispatches_once_after_retry() {
    use layer2_core::ids::AgentCommandId;
    use layer2_core::profiles::content_digest;
    use layer2_core::resource_access::ResourceActor;
    use layer2_core::sandbox::agent_io::AgentCommandStore;
    use mongodb::bson::{doc, DateTime, Document};

    const PROMPT: &str = "Inspect the prepared workspace";

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set");
    let client = Client::with_uri_str(&uri).await.unwrap();
    let mut fixture = scoped_startup::Fixture::new(client.clone()).await;
    super::first_message_cases::enable_startup_budget(&fixture.database).await;
    let h = &fixture.harness;
    let workspace = &h.workspace;
    let mut profile = agent_profile(Vec::new());
    profile.digest = content_digest(&profile.content).unwrap();
    let origin = AgentOrigin::Trigger {
        trigger_id: "trg_late_prompt_fixture".into(),
        launch_id: "lch_late_prompt_fixture".into(),
    };
    let original_admission = AgentAdmission {
        binding: None,
        created_by: None,
        owner: workspace.owner.clone(),
        workspace_id: workspace.id.clone(),
        agent_id: AgentId::generate(),
        worktree_id: WorktreeId::generate(),
        profile,
        capabilities: RuntimeCapabilities::new([RuntimeCapability::Conversation]),
        title: None,
        first_message: None,
        creation_key: format!("trigger-profile:{}", content_digest(&origin).unwrap()),
        origin,
        event_at: rfc3339_at(SystemTime::now()),
    };
    let agent = h
        .store
        .admit_agent(original_admission.clone())
        .await
        .unwrap()
        .creation()
        .agent
        .clone();
    assert_eq!(agent.status, AgentStatus::Starting);
    assert!(fixture.command(&agent).await.is_none());
    let launch = super::startup_cases::retained_launch_for_first_prompt(
        client,
        fixture.database.name(),
        h,
        &agent,
        PROMPT,
    )
    .await;
    let original_lease = fixture.admitted_lease(&agent.id).await;
    let key = original_lease
        .effect_keys(agent.id.as_str())
        .supervisor_operation_key("open_agent_complete");
    let (settled, release) = h
        .backend
        .pause_open_agent_complete_reply(&h.runtime, key.as_str());

    let (pending, settled_open) = tokio::time::timeout(Duration::from_secs(10), async {
        let attempt = fixture.try_run_startup_if_due(&agent.id);
        tokio::pin!(attempt);
        tokio::select! {
            settled = settled => settled.expect("Open must finish at the receiver"),
            finished = &mut attempt => panic!("startup returned before Open reply: {finished:?}"),
        }
        let settled_open = h.backend.snapshot(&h.runtime).await.unwrap();
        assert_eq!(settled_open.agents.len(), 1);
        assert_eq!(settled_open.worktrees.len(), 1);
        assert_eq!(settled_open.homes.len(), 1);
        let mut admission = original_admission;
        admission.origin = AgentOrigin::Trigger {
            trigger_id: launch.trigger_id.to_string(),
            launch_id: launch.id.to_string(),
        };
        admission.creation_key = format!("trigger:{}", content_digest(&admission.origin).unwrap());
        admission.created_by = Some(ResourceActor::Trigger {
            subject: agent.owner.clone(),
            launch_id: launch.id,
        });
        admission.event_at = rfc3339_at(SystemTime::now());
        admission.first_message = Some(
            FirstMessageRecord::new(&admission.creation_key, PROMPT, &admission.event_at).unwrap(),
        );
        let reused = h
            .store
            .admit_agent_reusing_profile(admission)
            .await
            .unwrap();
        assert!(matches!(&reused, AgentAdmissionResult::Existing(_)));
        assert_eq!(reused.creation().agent.id, agent.id);
        assert_eq!(reused.creation().agent.worktree_id, agent.worktree_id);
        assert_eq!(reused.creation().worktree.id, agent.worktree_id);
        let pending = fixture.command(&agent).await.unwrap();
        assert_eq!(pending.get_str("status").unwrap(), "pending_startup");
        assert!(fixture.wake.is_empty());
        assert!(h.backend.prompt_acceptances().is_empty());

        release.send(()).unwrap();
        let outcome = attempt.await.unwrap();
        assert!(!matches!(
            outcome,
            Some(super::super::agent_worker::ScheduleOutcome::Completed)
        ));
        (pending, settled_open)
    })
    .await
    .expect("bounded late first-prompt admission");

    let starting = h.stored(&agent.id).await;
    assert_eq!(starting.status, AgentStatus::Starting);
    assert!(starting.conversation.conversation_id.is_none());
    assert_eq!(fixture.command(&agent).await.unwrap(), pending);
    assert!(fixture.wake.is_empty());
    // Expire the old claim inside the disposable fixture. The normal claim
    // transaction must take over the original operation and receiver effect.
    let previous_claim = fixture.admitted_lease(&agent.id).await;
    let previous_fence = i64::try_from(previous_claim.op_fence).unwrap();
    let changed = fixture
        .database
        .collection::<Document>("agents")
        .update_one(
            doc! {"_id": agent.id.as_str(), "op_lease.op_id": &previous_claim.op_id,
            "op_lease.op_fence": previous_fence, "status": "starting"},
            doc! {"$set": {
                "op_lease.lease_until_ms": DateTime::now().timestamp_millis() - 1,
                "work_ready_at": rfc3339_at(SystemTime::now()),
            }},
        )
        .await
        .unwrap();
    assert_eq!(changed.matched_count, 1);
    assert!(matches!(
        fixture.run_startup(&agent.id).await,
        super::super::agent_worker::ScheduleOutcome::Completed
    ));
    assert_eq!(fixture.wake.try_recv().unwrap(), agent.id);
    assert!(fixture.wake.is_empty());

    let ready = h.stored(&agent.id).await;
    assert_eq!(ready.status, AgentStatus::Ready);
    assert_eq!(h.backend.snapshot(&h.runtime).await.unwrap(), settled_open);
    let slot = layer3_adapter::AgentSlot::new(agent.id.as_str());
    let conversation = settled_open.agents[&slot].to_string();
    assert_eq!(
        ready.conversation.conversation_id.as_deref(),
        Some(conversation.as_str())
    );
    let opens = h.backend.open_agent_complete_observations();
    assert!(opens.len() >= 2);
    assert!(opens.iter().all(|effect| {
        effect.request.request.rt_op_id == key.as_str()
            && effect.request.request.resources.agent_id == slot
    }));

    let released = fixture.command(&agent).await.unwrap();
    assert_eq!(released.get("_id"), pending.get("_id"));
    assert_eq!(released.get_str("status").unwrap(), "queued");
    assert!(released.get_i64("startup_release_fence").unwrap() > previous_fence);
    let authority = fixture.authority(&ready).await;
    let command_id = AgentCommandId(released.get_str("_id").unwrap().into());
    for holder in ["first-command-worker", "replacement-command-worker"] {
        let worker = super::sdk_conformance_tests::command_worker_for_startup(h, holder).await;
        authority
            .run(worker.run_scheduled(&command_id))
            .await
            .unwrap()
            .unwrap();
    }
    let accepts = h.backend.prompt_acceptances();
    let [prompt] = accepts.as_slice() else {
        panic!(
            "expected one native first-prompt acceptance, got {}",
            accepts.len()
        );
    };
    assert_eq!(prompt.slot, slot);
    assert_eq!(
        prompt.conversation_id,
        layer3_adapter::ConversationId::new(conversation.as_str())
    );
    assert!(matches!(
        prompt.content.as_slice(),
        [layer3_adapter::ContentBlock::Text(text)] if text.text == PROMPT
    ));
    let command = h.store.get_command(&command_id).await.unwrap().unwrap();
    assert_eq!(command.receipt.envelope.command_id, command_id);
    let turn = command.work.dispatch.unwrap();
    assert_eq!(
        prompt.prompt_id,
        layer3_adapter::PromptIdentity::new(
            &conversation,
            turn.runtime_generation,
            turn.turn_sequence
        )
    );
    let logs = h.store.agent_log(&agent.id, 0, 100).await.unwrap();
    assert_eq!(
        logs.iter()
            .filter(|entry| matches!(entry.kind, AgentLogKind::OwnerMessage { .. }))
            .count(),
        1
    );
    assert_eq!(
        fixture
            .command(&agent)
            .await
            .unwrap()
            .get_i64("startup_release_fence")
            .unwrap(),
        released.get_i64("startup_release_fence").unwrap()
    );
    assert_eq!(
        fixture
            .database
            .collection::<Document>("agent_commands")
            .count_documents(doc! {"agent_id": agent.id.as_str()})
            .await
            .unwrap(),
        1
    );
    fixture.database.drop().await.unwrap();
}

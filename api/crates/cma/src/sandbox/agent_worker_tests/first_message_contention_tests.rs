use super::*;

use mongodb::bson::doc;
use mongodb::options::ClientOptions;
use mongodb::Client;

use crate::store::MongoSandboxStore;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a failpoint-enabled replica set"]
async fn first_message_write_conflicts_retry_without_retaining_eighteen_minute_lease() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap();
    // One conflict is absorbed by the transaction loop; forty exhaust all five
    // transaction attempts in each of the eight fresh operation observations.
    // Forty-five also exhausts the first lease-release publication, proving
    // that transient contention there does not strand the 18-minute lease.
    for failures in [1_i32, 40, 45] {
        let suffix = uuid::Uuid::new_v4().simple().to_string();
        let app = format!("cma-first-message-contention-{suffix}");
        let database = format!("cma_first_message_contention_{suffix}");
        let admin = Client::with_uri_str(&uri).await.unwrap();
        let mut options = ClientOptions::parse(&uri).await.unwrap();
        options.app_name = Some(app.clone());
        let client = Client::with_options(options).unwrap();
        let store = Arc::new(MongoSandboxStore::open(&client, &database).await.unwrap());
        let mut harness =
            Harness::with_store(store.clone(), Arc::new(EmptyAgentSkillResolver), 1).await;
        harness.now = SystemTime::now();
        let agent = harness
            .admit_with_first_message("write-conflict", Vec::new(), Some("Run checks once"))
            .await;
        for _ in 0..5 {
            // Real Mongo claims advance ready_at by elapsed IO time. Use a
            // fresh observation for each step, as the production scheduler does.
            harness.run(&agent.id, SystemTime::now()).await;
        }
        let dispatching = harness.stored(&agent.id).await;
        assert_eq!(dispatching.work.step, AgentWorkStep::DispatchFirstMessage);
        let config = AgentWorkerConfig::new("agent-worker", DEPLOYMENT_ID);
        assert_eq!(config.lease_duration, Duration::from_secs(18 * 60));
        harness.worker = AgentWorker::new(
            AgentWorkerDependencies {
                store: store.clone(),
                adapter: harness.adapter.clone(),
                skills: Arc::new(EmptyAgentSkillResolver),
                registry: harness.registry.clone(),
                updates: harness.updates.clone(),
                operations: AgentOperationService::new(store.clone(), harness.registry.clone()),
            },
            config,
        );
        let sends = Arc::new(AtomicUsize::new(0));
        let sent = sends.clone();
        let input = ConversationInputSender::spawn(1, move |_| {
            sent.fetch_add(1, Ordering::SeqCst);
            async { Ok(()) }
        });
        let (_updates, receiver) = mpsc::channel(4);
        let attachment = harness
            .registry
            .attach(
                agent.id.clone(),
                dispatching.conversation.conversation_id.clone().unwrap(),
                1,
                dispatching.work.next_fence,
                RuntimeCapabilities::new([RuntimeCapability::Conversation]),
                input,
                receiver,
                Arc::new(NoopRecorder),
            )
            .unwrap();
        harness.registry.publish_and_activate(&attachment).unwrap();
        let before = SystemTime::now();
        let claimed = store
            .claim_agent_work(
                &agent.id,
                "agent-worker",
                rfc3339_at(before),
                rfc3339_at(before + Duration::from_secs(18 * 60)),
            )
            .await
            .unwrap()
            .unwrap();
        admin
            .database("admin")
            .run_command(doc! {
                "configureFailPoint": "failCommand", "mode": { "times": failures },
                "data": { "failCommands": ["update"], "appName": &app,
                    "errorCode": 112_i32, "errorLabels": ["TransientTransactionError"] },
            })
            .await
            .unwrap();
        let result = harness.worker.dispatch_first_message(claimed, before).await;
        admin
            .database("admin")
            .run_command(doc! { "configureFailPoint": "failCommand", "mode": "off" })
            .await
            .expect("disable owned failpoint before assertions");
        result.unwrap();
        if failures >= 40 {
            let retrying = harness.stored(&agent.id).await;
            assert_eq!(retrying.work.step, AgentWorkStep::DispatchFirstMessage);
            assert!(retrying.work.lease.is_none());
            assert_eq!(retrying.work.attempts, 1);
            assert_eq!(
                retrying.conversation.first_message.as_ref().unwrap().state,
                FirstMessageDelivery::Queued
            );
            assert_eq!(sends.load(Ordering::SeqCst), 0);
            let retry_at = SystemTime::UNIX_EPOCH
                + Duration::from_secs(
                    layer2_core::seconds_from_rfc3339(&retrying.work.ready_at).unwrap(),
                );
            assert!(retry_at <= SystemTime::now() + Duration::from_secs(1));
            assert!(retry_at >= before);
            assert!(harness.worker.run_one(&agent.id, retry_at).await.unwrap());
        }
        let accepted = harness.stored(&agent.id).await;
        assert_eq!(accepted.work.step, AgentWorkStep::None);
        assert!(accepted.work.lease.is_none());
        assert_eq!(
            accepted.conversation.first_message.as_ref().unwrap().state,
            FirstMessageDelivery::WriteConfirmed
        );
        assert_eq!(
            accepted
                .conversation
                .first_message
                .as_ref()
                .unwrap()
                .attempt,
            1
        );
        assert_eq!(sends.load(Ordering::SeqCst), 1);
        assert_eq!(
            store
                .agent_log(&agent.id, 0, 100)
                .await
                .unwrap()
                .iter()
                .filter(|entry| matches!(entry.kind, AgentLogKind::OwnerMessage { .. }))
                .count(),
            1
        );
        client.database(&database).drop().await.unwrap();
    }
}

pub(super) mod scoped_startup {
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
            panic!("startup qualification must not execute a control claim")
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

    pub(in crate::sandbox::agent_worker_tests) struct Fixture {
        pub harness: Harness<MongoSandboxStore>,
        pub database: mongodb::Database,
        pub wake: tokio::sync::broadcast::Receiver<AgentId>,
        routing: DispatchRouting,
        pub coordinator: Arc<OwnershipCoordinator>,
    }

    impl Fixture {
        pub async fn new(client: Client) -> Self {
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
                    .unwrap(),
            );
            let skills: Arc<dyn AgentSkillResolver> = Arc::new(EmptyAgentSkillResolver);
            let mut harness =
                Harness::with_store_services_home(store.clone(), skills.clone(), 2, None, true)
                    .await;
            harness.backend.record_receiver_observations();
            harness.now = SystemTime::now();
            let (notify, wake) = tokio::sync::broadcast::channel(8);
            harness.worker = AgentWorker::new(
                AgentWorkerDependencies {
                    store: store.clone(),
                    adapter: harness.adapter.clone(),
                    skills,
                    registry: harness.registry.clone(),
                    updates: harness.updates.clone(),
                    operations: AgentOperationService::new(store.clone(), harness.registry.clone()),
                },
                AgentWorkerConfig::new(MEMBER, DEPLOYMENT_ID)
                    .with_ownership(Some(coordinator.clone()))
                    .with_command_wake(notify),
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
    use super::startup_publication_tests::aborted::startup_hold;
    use layer2_core::sandbox::agent_io::{AgentCommandWorkerStore, CommandClaimRequest};

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set");
    for first in [Some("Original startup prompt"), None] {
        let mut fixture =
            scoped_startup::Fixture::new(Client::with_uri_str(&uri).await.unwrap()).await;
        super::first_message_cases::enable_startup_budget(&fixture.database).await;
        let agent = fixture
            .harness
            .admit_with_first_message("atomic-ready", Vec::new(), first)
            .await;
        let lease = fixture.admitted_lease(&agent.id).await;
        let key = lease
            .effect_keys(agent.id.as_str())
            .supervisor_operation_key("open_agent_complete");
        let (settled, release) = fixture
            .harness
            .backend
            .pause_open_agent_complete_reply(&fixture.harness.runtime, key.as_str());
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
            let starting = fixture.harness.stored(&agent.id).await;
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
        let ready = fixture.harness.stored(&agent.id).await;
        assert_eq!(ready.status, AgentStatus::Ready);
        let snapshot = fixture
            .harness
            .backend
            .snapshot(&fixture.harness.runtime)
            .await
            .unwrap();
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
    super::startup_publication_tests::aborted::unconfirmed_ready_stays_in_recovery().await;
    super::first_message_publication_tests::preempt_ready_replay().await;
    super::first_message_cases::crash_before_first_prompt_write_keeps_the_original_binding().await;
}

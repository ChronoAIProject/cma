use super::*;
use crate::store::{MongoProfileStore, MongoSandboxStore};
use layer2_core::agent_ownership::{ScopedCandidate, WorkScope, PROTOCOL_VERSION};
use layer2_core::sandbox::lifecycle::MajorOpKind;
use layer2_core::sandbox::store::{AgentStartupClaim, AgentWorkClaimError, SandboxStoreError};
use layer2_core::sandbox::{AgentTitle, AgentTitleStore};
use mongodb::bson::{doc, Bson, Document};
use mongodb::event::{command::CommandEvent, EventHandler};
use mongodb::{options::ClientOptions, Client};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Mutex,
};

#[derive(Clone, Copy)]
enum InterveningWrite {
    Title,
    Runtime,
}

struct Intervention {
    agent: AgentId,
    write: InterveningWrite,
}

struct WorkspaceAdvance {
    id: layer2_core::ids::WorkspaceId,
    transaction: usize,
}

struct RecoveryRead {
    workspace_reads_remaining: usize,
    claim_expires_at: SystemTime,
}

#[derive(Default)]
struct Trace {
    workspace_advance: Mutex<Option<WorkspaceAdvance>>,
    publish_ready_workspace: Mutex<Option<Workspace>>,
    deliver_initial_credential: Mutex<Option<layer2_core::SandboxId>>,
    recovery_read: Mutex<Option<RecoveryRead>>,
    expire_recovery_publication: Mutex<Option<SystemTime>>,
    repair_after_abort: Mutex<Option<AgentId>>,
    intervention: Mutex<Option<Intervention>>,
    bodies: AtomicUsize,
    commits: AtomicUsize,
}

struct Fixture {
    admin: Client,
    app: String,
    database: String,
    trace: Arc<Trace>,
    bootstrap: BootstrapHarness<MongoSandboxStore>,
    coordinator: Option<Arc<layer2_core::agent_ownership::OwnershipCoordinator>>,
}

impl Fixture {
    async fn new() -> Self {
        Self::with_workspace_retry(false).await
    }

    async fn with_workspace_retry(enabled: bool) -> Self {
        Self::with_options(enabled, false).await
    }

    async fn with_options(enabled: bool, scoped_lineage: bool) -> Self {
        let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI")
            .expect("a disposable replica set is required");
        let suffix = uuid::Uuid::new_v4().simple().to_string();
        let app = format!("cma-lifecycle-publication-{suffix}");
        let database = format!("cma_lifecycle_publication_{suffix}");
        let admin = Client::with_uri_str(&uri).await.unwrap();
        let observer = Arc::new(MongoSandboxStore::open(&admin, &database).await.unwrap());
        let trace = Arc::new(Trace::default());
        let callback = trace.clone();
        let mut options = ClientOptions::parse(&uri).await.unwrap();
        options.app_name = Some(app.clone());
        options.command_event_handler = Some(EventHandler::callback(move |event| match event {
            CommandEvent::Started(event) => {
                if event.command.get_str("find").ok() == Some("workspaces")
                    && !event.command.contains_key("autocommit")
                    && callback.bodies.load(Ordering::SeqCst) != 0
                {
                    let hold = callback.recovery_read.lock().unwrap().take_if(|read| {
                        read.workspace_reads_remaining -= 1;
                        read.workspace_reads_remaining == 0
                    });
                    if let Some(hold) = hold {
                        let remaining = hold
                            .claim_expires_at
                            .duration_since(SystemTime::now())
                            .expect("the recovery read must start with the original lease live");
                        std::thread::sleep(remaining + Duration::from_millis(100));
                    }
                }
                let starts_body = if scoped_lineage {
                    event.command.get_str("comment").ok() == Some("agent.startup_lineage")
                } else {
                    event.command.get_bool("startTransaction").ok() == Some(true)
                };
                let delivers_during_startup_claim = scoped_lineage
                    && event.command.get_str("aggregate").ok() == Some("agents")
                    && event.command.get_array("pipeline").is_ok_and(|pipeline| {
                        pipeline
                            .get(1)
                            .and_then(Bson::as_document)
                            .is_some_and(|stage| {
                                stage.get_document("$set").is_ok_and(|fields| {
                                    fields.get_str("claim_time").ok() == Some("$$NOW")
                                })
                            })
                    })
                    && callback
                        .deliver_initial_credential
                        .lock()
                        .unwrap()
                        .is_some();
                if starts_body || delivers_during_startup_claim {
                    parent_interleaving::advance(&callback, &observer);
                }
                if event.command_name == "commitTransaction" {
                    callback.commits.fetch_add(1, Ordering::SeqCst);
                }
            }
            CommandEvent::Failed(event)
                if event.command_name == "update"
                    && event
                        .failure
                        .contains_label(mongodb::error::TRANSIENT_TRANSACTION_ERROR) =>
            {
                let repair = callback.repair_after_abort.lock().unwrap().take();
                if let Some(id) = repair {
                    tokio::task::block_in_place(|| {
                        tokio::runtime::Handle::current()
                            .block_on(lineage::repair_workspace_commit(&observer, &id));
                    });
                }
                let intervention = callback.intervention.lock().unwrap().take();
                if let Some(intervention) = intervention {
                    tokio::task::block_in_place(|| {
                        tokio::runtime::Handle::current()
                            .block_on(intervene(&observer, intervention));
                    });
                }
            }
            _ => {}
        }));
        let client = Client::with_options(options).unwrap();
        if scoped_lineage {
            let scoped =
                ScopedBootstrap::with_database(client, database.clone(), false, false, enabled)
                    .await;
            return Self {
                admin,
                app,
                database,
                trace,
                bootstrap: scoped.bootstrap,
                coordinator: Some(scoped.coordinator),
            };
        }
        let store = Arc::new(
            MongoSandboxStore::open(&client, &database)
                .await
                .unwrap()
                .with_workspace_authority_retry(enabled),
        );
        store.install_sandbox_admission_routing_fixture().unwrap();
        let profiles = MongoProfileStore::open(&client, &database).await.unwrap();
        let bootstrap =
            BootstrapHarness::with_worker_config(store, &profiles, |config| config).await;
        Self {
            admin,
            app,
            database,
            trace,
            bootstrap,
            coordinator: None,
        }
    }

    async fn claim(&self, id: &AgentId) -> (Agent, SystemTime) {
        self.claim_for(id, Duration::from_secs(60)).await
    }

    async fn claim_startup(
        &self,
        waiting: &Agent,
        retry_revision: Option<u64>,
    ) -> Result<Option<AgentStartupClaim>, AgentWorkClaimError> {
        let shard_id = layer2_core::sandbox_shard_id(waiting.sandbox_id.as_str());
        let scope = WorkScope {
            member_instance_id: "bootstrap-worker",
            protocol: PROTOCOL_VERSION,
            buckets: std::slice::from_ref(&shard_id),
            placement_revision: 1,
        };
        let candidate = ScopedCandidate {
            id: waiting.id.clone(),
            sandbox_id: waiting.sandbox_id.clone(),
            shard_id,
            placement_revision: scope.placement_revision,
        };
        self.bootstrap
            .harness
            .store
            .claim_in(&scope, &candidate, SystemTime::now(), retry_revision)
            .await
    }

    async fn claim_for(&self, id: &AgentId, lease: Duration) -> (Agent, SystemTime) {
        let now = SystemTime::now();
        let agent = self
            .bootstrap
            .harness
            .store
            .claim_agent_work(
                id,
                "bootstrap-worker",
                rfc3339_at(now),
                rfc3339_at(now + lease),
            )
            .await
            .unwrap()
            .unwrap();
        (agent, now)
    }

    async fn fault(&self, mode: Bson, data: Document) {
        self.trace.bodies.store(0, Ordering::SeqCst);
        self.trace.commits.store(0, Ordering::SeqCst);
        set_failpoint(&self.admin, mode, data).await;
    }

    async fn transient(&self, mode: Bson) {
        self.fault(
            mode,
            doc! {"appName": &self.app, "failCommands": ["update"],
                "errorCode": 112_i32, "errorLabels": ["TransientTransactionError"],
            },
        )
        .await;
    }

    async fn disable(&self) {
        self.admin
            .database("admin")
            .run_command(doc! {
                "configureFailPoint":"failCommand", "mode":"off",
            })
            .await
            .unwrap();
    }

    async fn cleanup(&self) {
        self.admin.database(&self.database).drop().await.unwrap();
    }
}

async fn intervene(store: &MongoSandboxStore, intervention: Intervention) {
    match intervention.write {
        InterveningWrite::Title => {
            let title = AgentTitle::new("Title saved during the aborted publication").unwrap();
            store
                .set_user_agent_title(&intervention.agent, &title, rfc3339_at(SystemTime::now()))
                .await
                .unwrap();
        }
        InterveningWrite::Runtime => {
            let agent = store.get_agent(&intervention.agent).await.unwrap().unwrap();
            let mut sandbox = store.get_sandbox(&agent.sandbox_id).await.unwrap().unwrap();
            let expected = sandbox.revision;
            let runtime = sandbox.runtime.as_mut().unwrap();
            runtime.runtime_id = "replacement-runtime".into();
            sandbox.lifecycle.runtime_generation_high_water += 1;
            runtime.provision_generation = Some(sandbox.lifecycle.runtime_generation_high_water);
            sandbox.revision += 1;
            store.save_sandbox(expected, sandbox).await.unwrap();
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing to a disposable replica set"]
async fn aborted_wait_publication_rebuilds_only_with_original_parent_authority() {
    for write in [InterveningWrite::Title, InterveningWrite::Runtime] {
        let fixture = Fixture::new().await;
        let h = &fixture.bootstrap.harness;
        let waiting = fixture.bootstrap.admit(None).await;
        fixture.bootstrap.ready().await;
        let (claimed, now) = fixture.claim(&waiting.id).await;
        let requests_before = h.backend.requests().await.len();
        *fixture.trace.intervention.lock().unwrap() = Some(Intervention {
            agent: claimed.id.clone(),
            write,
        });
        fixture
            .transient(Bson::Document(doc! {"times": 1_i32}))
            .await;

        let result = h
            .worker
            .execute_claimed_for_test(claimed.clone(), now)
            .await;
        fixture.disable().await;
        assert!(fixture.trace.intervention.lock().unwrap().is_none());
        let agent = h.stored(&waiting.id).await;
        let logs = h.store.agent_log(&waiting.id, 0, 100).await.unwrap();
        let logged = logs
            .iter()
            .filter(|entry| matches!(entry.kind, AgentLogKind::ConversationOpened { .. }))
            .count();
        assert_eq!(h.backend.requests().await.len(), requests_before);
        match write {
            InterveningWrite::Title => {
                result.unwrap();
                assert_eq!(agent.status, AgentStatus::Starting);
                assert_eq!(
                    agent.operation_lease().map(|lease| lease.op_kind),
                    Some(MajorOpKind::StartAgent)
                );
                assert!(agent.has_no_runtime_effects());
                assert_eq!(
                    agent.title.as_deref(),
                    Some("Title saved during the aborted publication")
                );
                assert_eq!((logged, agent.work.attempts), (0, 0));
                let worktree = h
                    .store
                    .get_worktree(&agent.worktree_id)
                    .await
                    .unwrap()
                    .unwrap();
                assert_eq!(worktree.status, WorktreeStatus::Creating);
                assert_eq!(
                    Some(&worktree.base_commit),
                    fixture.bootstrap.ready_workspace.resolved_commit.as_ref()
                );
                assert_eq!(fixture.trace.bodies.load(Ordering::SeqCst), 2);
            }
            InterveningWrite::Runtime => {
                assert!(matches!(result, Err(SandboxStoreError::Conflict)));
                assert_eq!(agent, claimed);
                assert_eq!(logged, 0);
                assert_eq!(fixture.trace.bodies.load(Ordering::SeqCst), 1);
            }
        }
        fixture.cleanup().await;
    }
}

async fn set_failpoint(client: &Client, mode: Bson, data: Document) {
    let mut command = doc! {"configureFailPoint": "failCommand", "mode": mode};
    if !data.is_empty() {
        command.insert("data", data);
    }
    client.database("admin").run_command(command).await.unwrap();
}

#[path = "lifecycle_publication/native_failure_tests.rs"]
mod native_failure;

#[path = "lifecycle_publication/parent_interleaving.rs"]
mod parent_interleaving;

#[path = "lifecycle_publication/workspace_binding.rs"]
mod workspace_binding;

#[path = "lifecycle_publication/lineage_tests.rs"]
mod lineage;
mod startup_worker_stack_tests;

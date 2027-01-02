//! Retained Reconnect park regressions: retirement after a verified attachment, and custody.
use super::*;
use crate::store::agent_failure_pacing::ConnectionRetryAdmission;
use crate::store::agent_inspection_park::FIELD;
use layer2_core::agent_ownership::{WorkScope, PROTOCOL_VERSION};
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::AgentConnectionRecoveryCandidate;
use mongodb::options::ClientOptions;

const RETIREMENT: &str = "confirmed_retained_park_survives_a_failed_removal";
const CUSTODY: &str = "retained_park_custody_follows_the_settled_operation_fence";

/// The application name of the successor whose park removal the failpoint refuses.
pub(super) const REMOVAL_CLIENT: &str = "retained-park-removal";

#[test]
#[ignore = "requires a disposable MongoDB replica set"]
fn confirmed_retained_park_survives_a_failed_removal() {
    on_test_thread(|| async {
        let fixture = Retained::start(RETIREMENT, "auth").await;
        let agent = &fixture.agent;
        let first = fixture.owner(&fixture.client, "first").await;
        assert_eq!(first.reconnect(agent).await.unwrap(), 0);
        let park = fixture
            .park()
            .await
            .expect("a refused inspection must persist its park");
        let park_id = park.get_str("id").unwrap().to_owned();
        first.release(agent).await;
        assert!(first
            .store
            .core()
            .requeue_inspection_park(agent.id.as_str(), &park_id)
            .await
            .unwrap());
        fixture.runtime.repair();

        // The successor claims and confirms the park; its third Agent update, the
        // removal, fails after the receiver accepted and the attachment was verified.
        let mut options = ClientOptions::parse(fixture.uri()).await.unwrap();
        options.app_name = Some(REMOVAL_CLIENT.into());
        let failing = Client::with_options(options).unwrap();
        let second = fixture.owner(&failing, "second").await;
        let admin = fixture.client.database("admin");
        admin
            .run_command(doc! {
                "configureFailPoint": "failCommand", "mode": {"skip": 2_i32},
                "data": {"failCommands": ["update"], "appName": REMOVAL_CLIENT,
                    "namespace": format!("{}.agents", fixture.name), "errorCode": 2_i32},
            })
            .await
            .unwrap();
        let repaired = second.reconnect(agent).await;
        admin
            .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
            .await
            .unwrap();
        assert_eq!(
            repaired.unwrap(),
            1,
            "a confirmed park completes the reviewed retry"
        );
        let confirmed = fixture
            .park()
            .await
            .expect("the failed removal leaves the park");
        let epoch = second.epoch(agent).await;
        assert_ne!(confirmed.get_str("id").unwrap(), park_id);
        assert!(confirmed.get_bool("retry_claimed").unwrap());
        assert!(
            confirmed.get_bool("inspection_confirmed").unwrap(),
            "the receiver's acceptance is durable before the removal"
        );
        assert_eq!(confirmed.get_i64("epoch").unwrap(), epoch);
        assert_eq!(
            fixture
                .row()
                .await
                .get_i64("agent_manager_work_epoch")
                .unwrap(),
            epoch
        );
        assert!(!second
            .store
            .agent_inspection_parked(&agent.id)
            .await
            .unwrap());
        let confirmed_id = confirmed.get_str("id").unwrap();
        assert!(
            !second
                .store
                .core()
                .requeue_inspection_park(agent.id.as_str(), confirmed_id)
                .await
                .unwrap(),
            "a confirmed park cannot be requeued"
        );
        let counts = fixture.runtime.receiver_counts();
        second.release(agent).await;

        // A stale cleanup admitted against the confirmed park leaves a newer park intact.
        let third = fixture.owner(&fixture.client, "third").await;
        let mut newer = confirmed.clone();
        for field in ["inspection_confirmed", "retry_claimed", "probe_spent"] {
            newer.remove(field);
        }
        newer.insert("id", uuid::Uuid::new_v4().to_string());
        newer.insert("generation", confirmed.get_i64("generation").unwrap() + 1);
        let current = third.store.get_agent(&agent.id).await.unwrap().unwrap();
        let candidate = AgentConnectionRecoveryCandidate::from_agent(&current).unwrap();
        let authority = third.manager.acquire(&agent.id).await.unwrap().unwrap();
        authority
            .run(async {
                let now = SystemTime::now();
                let admission = third.store.admit_connection_retry(&candidate, now).await;
                let ConnectionRetryAdmission::Due(observed) = admission.unwrap() else {
                    panic!("the confirmed park must admit its cleanup");
                };
                fixture.replace_park(Some(&newer)).await;
                let cleanup = third.store.claim_retained_inspection(observed).await;
                assert!(matches!(
                    cleanup.unwrap(),
                    ConnectionRetryAdmission::Superseded
                ));
            })
            .await
            .unwrap();
        assert_eq!(
            fixture.park().await,
            Some(newer),
            "a stale cleanup leaves the newer park"
        );
        assert_eq!(fixture.runtime.receiver_counts(), counts);

        // The replacement owner removes the confirmed park without a receiver exchange.
        fixture.replace_park(Some(&confirmed)).await;
        assert_eq!(third.reconnect(agent).await.unwrap(), 0);
        assert!(
            !fixture.row().await.contains_key(FIELD),
            "the replacement owner retires the park"
        );
        assert_eq!(
            fixture.runtime.receiver_counts(),
            counts,
            "cleanup needs no receiver"
        );
        fixture.client.database(&fixture.name).drop().await.unwrap();
    });
}

#[test]
#[ignore = "requires a disposable MongoDB replica set"]
fn retained_park_custody_follows_the_settled_operation_fence() {
    on_test_thread(|| async {
        let fixture = Retained::start(CUSTODY, "auth").await;
        let agent = &fixture.agent;
        let ready = fixture.row().await;
        let envelope = ready.get_document("op_lease").unwrap();
        assert_eq!(
            envelope.len(),
            1,
            "numbered Ready settles its operation custody"
        );
        let fence = envelope.get_i64("op_fence").unwrap();
        assert!(fence > 0);
        let first = fixture.owner(&fixture.client, "first").await;
        assert_eq!(first.reconnect(agent).await.unwrap(), 0);
        let park = fixture
            .park()
            .await
            .expect("a refused inspection must persist its park");
        let connection = park.get_document("connection").unwrap();
        assert_eq!(connection.get_i64("settled_fence").unwrap(), fence);
        assert!(first
            .store
            .agent_inspection_parked(&agent.id)
            .await
            .unwrap());

        // Custody compares an int32 fence by value and never fails on a malformed envelope.
        let park_id = park.get_str("id").unwrap().to_owned();
        let int32 = i32::try_from(fence).unwrap();
        for (envelope, parked) in [
            (
                mongodb::bson::Bson::Document(doc! {"op_fence": int32}),
                true,
            ),
            (doc! {"op_fence": "malformed"}.into(), false),
            (doc! {"op_fence": fence, "unexpected": true}.into(), false),
            (mongodb::bson::Bson::Null, false),
            (doc! {"op_fence": fence}.into(), true),
        ] {
            fixture.set(doc! {"op_lease": envelope.clone()}).await;
            let observed = first.store.agent_inspection_parked(&agent.id).await;
            assert_eq!(observed.unwrap(), parked, "envelope {envelope}");
            if !parked {
                let review = first
                    .store
                    .core()
                    .requeue_inspection_park(agent.id.as_str(), &park_id)
                    .await;
                assert!(!review.unwrap(), "envelope {envelope} cannot be requeued");
            }
        }

        // A numbered admission on the same Agent and conversation supersedes the park.
        let standalone = MongoSandboxStore::open(&fixture.client, &fixture.name).await;
        let standalone = standalone.unwrap();
        let request = AgentStopRequest {
            target: AgentControlTarget::from(agent),
            reason: AgentStopReason::Owner,
            requested_at: layer2_core::rfc3339_at(SystemTime::now()),
        };
        standalone.schedule_agent_stop(request).await.unwrap();
        let admitted = fixture
            .row()
            .await
            .get_document("op_lease")
            .unwrap()
            .clone();
        assert_eq!(admitted.get_str("op_kind").unwrap(), "stop_agent");
        assert!(admitted.get_i64("op_fence").unwrap() > fence);
        assert!(
            !first
                .store
                .agent_inspection_parked(&agent.id)
                .await
                .unwrap(),
            "a new operation supersedes the park"
        );
        let now = layer2_core::rfc3339_at(SystemTime::now());
        let due = standalone.due_agent_work(&now, 10).await.unwrap();
        assert!(
            due.contains(&agent.id),
            "discovery schedules the new operation"
        );
        assert!(
            !first
                .store
                .core()
                .requeue_inspection_park(agent.id.as_str(), &park_id)
                .await
                .unwrap(),
            "a superseded park cannot be requeued"
        );
        let row = fixture.row().await;
        assert_eq!(row.get_document("op_lease").unwrap(), &admitted);

        // The Stop settles: its later settled fence still cannot match the park.
        fixture.runtime.repair();
        first.release(agent).await;
        let settler = fixture.owner(&fixture.client, "settler").await;
        assert!(settler.stop(agent).await, "the admitted Stop settles");
        let row = fixture.row().await;
        let settled = row.get_document("agent_settled_operation").unwrap();
        let admitted_id = admitted.get_str("op_id").unwrap();
        assert_eq!(settled.get_str("operation_id").unwrap(), admitted_id);
        assert!(settled.get_i64("op_fence").unwrap() > fence);
        assert!(!settler
            .store
            .agent_inspection_parked(&agent.id)
            .await
            .unwrap());
        let review = settler
            .store
            .core()
            .requeue_inspection_park(agent.id.as_str(), &park_id)
            .await;
        assert!(
            !review.unwrap(),
            "a park from an earlier settled fence cannot be requeued"
        );
        fixture.client.database(&fixture.name).drop().await.unwrap();

        // An executing Turn keeps its existing refusal path and writes no retained park.
        let fixture = Retained::start(CUSTODY, "auth").await;
        let agent = &fixture.agent;
        let settled = fixture
            .row()
            .await
            .get_document("op_lease")
            .unwrap()
            .clone();
        let mut turn = operation_lease("retained-turn", MajorOpKind::Turn, NOW);
        turn.op_fence = u64::try_from(settled.get_i64("op_fence").unwrap() + 1).unwrap();
        turn.phase = OpExecPhase::Executing;
        let turn = mongodb::bson::serialize_to_document(&turn).unwrap();
        fixture.set(doc! {"op_lease": &turn}).await;
        let before = fixture.runtime.receiver_counts();
        let owner = fixture.owner(&fixture.client, "turn").await;
        assert!(
            owner.reconnect(agent).await.is_err(),
            "the receiver refuses the Turn"
        );
        let after = fixture.runtime.receiver_counts();
        assert_eq!(
            after[0],
            before[0] + 1,
            "Reconnect reached the receiver challenge"
        );
        let row = fixture.row().await;
        assert_eq!(row.get_document("op_lease").unwrap(), &turn);
        assert!(
            !row.contains_key(FIELD),
            "an executing Turn has no retained park custody"
        );
        fixture.client.database(&fixture.name).drop().await.unwrap();
    });
}

pub(super) fn on_test_thread<F, Fut>(test: F)
where
    F: FnOnce() -> Fut + Send + 'static,
    Fut: std::future::Future<Output = ()>,
{
    // The joined owner takeovers nest deep debug state machines.
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            runtime.block_on(test())
        })
        .unwrap()
        .join()
        .unwrap();
}

/// A Ready Agent whose numbered Open recorded the fixture receiver's binding and Home.
pub(super) struct Retained {
    pub(super) selector: &'static str,
    pub(super) client: Client,
    pub(super) name: String,
    pub(super) agent: Agent,
    pub(super) home: l3::HomeVolumeAttachment,
    pub(super) runtime: Runtime,
}

impl Retained {
    pub(super) async fn start(selector: &'static str, refusal: &'static str) -> Self {
        let client = Client::with_uri_str(Self::uri_of()).await.unwrap();
        let name = format!("retained_park_{}", uuid::Uuid::new_v4().simple());
        let store = MongoSandboxStore::open(&client, &name).await.unwrap();
        let binding = retained_binding(HANDLE);
        let claimed = Box::pin(claim_startup_fixture_bound(
            &store,
            "retained",
            binding,
            retained_home,
        ))
        .await;
        let home = claimed.sandbox.lifecycle.home.as_ref().unwrap();
        let home = home.attachment().unwrap();
        let agent = Box::pin(publish_ready_fixture(&store, claimed, "retained")).await;
        let workspace = store
            .get_workspace(&agent.workspace_id)
            .await
            .unwrap()
            .unwrap();
        let mut worktree = store
            .get_worktree(&agent.worktree_id)
            .await
            .unwrap()
            .unwrap();
        let revision = worktree.revision;
        worktree.path = format!("{}/.worktrees/{}", workspace.path, worktree.name);
        worktree.base_commit = workspace.resolved_commit.unwrap();
        worktree.revision += 1;
        store.save_worktree(revision, worktree).await.unwrap();
        let runtime = Runtime::start(refusal).await;
        Self {
            selector,
            client,
            name,
            agent,
            home,
            runtime,
        }
    }

    fn uri_of() -> String {
        std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap()
    }

    pub(super) fn uri(&self) -> String {
        Self::uri_of()
    }

    /// Raw Agent rows as a majority of the replica set has committed them.
    fn agents(&self) -> mongodb::Collection<mongodb::bson::Document> {
        let options = mongodb::options::CollectionOptions::builder()
            .read_concern(mongodb::options::ReadConcern::majority())
            .build();
        self.client
            .database(&self.name)
            .collection_with_options("agents", options)
    }

    pub(super) async fn row(&self) -> mongodb::bson::Document {
        let filter = doc! {"_id": self.agent.id.as_str()};
        self.agents().find_one(filter).await.unwrap().unwrap()
    }

    pub(super) async fn park(&self) -> Option<mongodb::bson::Document> {
        self.row().await.get_document(FIELD).ok().cloned()
    }

    pub(super) async fn set(&self, fields: mongodb::bson::Document) {
        let filter = doc! {"_id": self.agent.id.as_str()};
        let updated = self
            .agents()
            .update_one(filter, doc! {"$set": fields})
            .await;
        assert_eq!(updated.unwrap().matched_count, 1);
    }

    pub(super) async fn replace_park(&self, park: Option<&mongodb::bson::Document>) {
        let filter = doc! {"_id": self.agent.id.as_str()};
        let update = match park {
            Some(park) => doc! {"$set": {FIELD: park.clone()}},
            None => doc! {"$unset": {FIELD: ""}},
        };
        self.agents().update_one(filter, update).await.unwrap();
    }

    /// An owner whose worker publishes its deferred command wakes to the returned receiver.
    pub(super) async fn owner_with_wake(
        &self,
        client: &Client,
        id: &'static str,
    ) -> (Owner, tokio::sync::broadcast::Receiver<AgentId>) {
        let (wake, wakes) = tokio::sync::broadcast::channel(16);
        let owner = self
            .owner_with(client, id, |config| config.with_command_wake(wake))
            .await;
        (owner, wakes)
    }

    pub(super) async fn owner(&self, client: &Client, id: &'static str) -> Owner {
        self.owner_with(client, id, |config| config).await
    }

    async fn owner_with(
        &self,
        client: &Client,
        id: &'static str,
        configure: impl FnOnce(AgentWorkerConfig) -> AgentWorkerConfig,
    ) -> Owner {
        let store = MongoSandboxStore::open(client, &self.name).await.unwrap();
        let store = store.enable_agent_ownership(id.into()).await.unwrap();
        let store = Arc::new(store.with_agent_inspection_parking(true));
        let owners = store.agent_ownership.as_ref().unwrap().clone();
        let manager = OwnershipCoordinator::register(owners, member(id))
            .await
            .unwrap();
        let transport = self.runtime.transport.clone();
        let home = self.home.clone();
        let worker = build_worker_with(store.clone(), manager.clone(), transport, home, configure);
        Owner {
            selector: self.selector,
            store,
            manager,
            worker,
            id,
        }
    }
}

pub(super) struct Owner {
    pub(super) selector: &'static str,
    pub(super) store: Arc<MongoSandboxStore>,
    pub(super) manager: Arc<OwnershipCoordinator>,
    pub(super) worker: Arc<AgentWorker>,
    pub(super) id: &'static str,
}

impl Owner {
    pub(super) async fn reconnect(&self, agent: &Agent) -> Result<usize, SandboxStoreError> {
        let (worker, store, id) = (self.worker.clone(), self.store.clone(), self.id);
        let sandbox = agent.sandbox_id.clone();
        let label = format!("{} {}", self.selector, self.id);
        on_production_worker(label, move || async move {
            let buckets = [layer2_core::sandbox_shard_id(sandbox.as_str())];
            let scope = WorkScope {
                member_instance_id: id,
                protocol: PROTOCOL_VERSION,
                buckets: &buckets,
                placement_revision: 1,
            };
            let connections = worker.scoped_connections(store);
            connections.reconcile_in(&scope, SystemTime::now()).await
        })
        .await
    }

    pub(super) async fn stop(&self, agent: &Agent) -> bool {
        let (worker, id) = (self.worker.clone(), agent.id.clone());
        let label = format!("{} {} stop", self.selector, self.id);
        let run = on_production_worker(label, move || async move {
            worker.run_one(&id, SystemTime::now()).await
        });
        run.await.unwrap()
    }

    pub(super) async fn epoch(&self, agent: &Agent) -> i64 {
        let owners = self.store.agent_ownership.as_ref().unwrap();
        let owner = owners.owner(&agent.id).await.unwrap().unwrap();
        i64::try_from(owner.token.epoch).unwrap()
    }

    pub(super) async fn release(&self, agent: &Agent) {
        let owners = self.store.agent_ownership.as_ref().unwrap();
        owners.heartbeat(self.id, true).await.unwrap();
        tokio::time::timeout(Duration::from_secs(18), async {
            while owners.owner(&agent.id).await.unwrap().is_some() {
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        })
        .await
        .expect("the owner did not release the Agent");
    }
}

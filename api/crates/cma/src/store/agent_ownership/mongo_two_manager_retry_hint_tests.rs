use super::*;
use crate::sandbox::ownership_retry_hint::{AdvisoryDecision, OwnershipRetryHints};
use crate::store::agent_failure_pacing::{
    ownership::FIELD as HINT, ConnectionRetryAdmission, ConnectionRetryObservation,
    ConnectionRetryRefusal,
};
use crate::store::sandbox_maintenance::mongo_integration_tests::database;
use crate::store::sandbox_mongo_integration_tests::ready_conversation_fixture;
use crate::store::MongoSandboxStore;
use layer2_core::agent_ownership::Authority;
use layer2_core::sandbox::store::{AgentConnectionRecoveryCandidate, AgentStore, SandboxStore};
use layer2_core::sandbox::Agent;
use layer3_adapter::owner_protocol::{OWNER_PROTOCOL_VERSION, RECEIVER_LEASE_MS};
use mongodb::bson::{Bson, DateTime};
use mongodb::event::{command::CommandEvent, EventHandler};
use mongodb::options::ClientOptions;
use std::sync::{mpsc, Mutex};
use std::time::SystemTime;
use tokio::task::JoinHandle;

const RETRY: &str = "retained_connection_retry_v1";
const DELAY: Duration = Duration::from_secs(60);

enum PausePoint {
    Before(&'static str, &'static str),
    After(&'static str, &'static str),
}

struct Gate {
    arrived: Arc<Notify>,
    resume: mpsc::Sender<()>,
}

impl Gate {
    async fn arrived(&self) {
        tokio::time::timeout(Duration::from_secs(5), self.arrived.notified())
            .await
            .expect("retry writer did not reach its Mongo command boundary");
    }

    fn resume(self) {
        self.resume.send(()).unwrap();
    }
}

async fn monitored_client(point: PausePoint) -> (Client, Gate) {
    let arrived = Arc::new(Notify::new());
    let (resume, released) = mpsc::channel();
    let state = Mutex::new(Some((None, released)));
    let mut options = ClientOptions::parse(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    let notify = arrived.clone();
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        let pause = {
            let mut state = state.lock().unwrap();
            let Some((request, _)) = state.as_mut() else {
                return;
            };
            let (command, collection) = match point {
                PausePoint::Before(command, collection)
                | PausePoint::After(command, collection) => (command, collection),
            };
            match event {
                CommandEvent::Started(event)
                    if event.command.get_str(command).ok() == Some(collection)
                        && event.command.get_bool("autocommit").is_ok_and(|auto| !auto) =>
                {
                    if matches!(point, PausePoint::Before(..)) {
                        state.take()
                    } else {
                        *request = Some(event.request_id);
                        None
                    }
                }
                CommandEvent::Succeeded(event) if *request == Some(event.request_id) => {
                    state.take()
                }
                _ => None,
            }
        };
        if let Some((_, released)) = pause {
            notify.notify_one();
            released
                .recv_timeout(Duration::from_secs(10))
                .expect("test did not release the paused retry command");
        }
    }));
    (
        Client::with_options(options).unwrap(),
        Gate { arrived, resume },
    )
}

struct Fixture {
    client: Client,
    name: String,
    store: MongoSandboxStore,
    writer: MongoSandboxStore,
    agent: Agent,
    authority: Arc<Authority>,
    candidate: AgentConnectionRecoveryCandidate,
    observed: Arc<ConnectionRetryObservation>,
    now: SystemTime,
}

impl Fixture {
    async fn new(point: Option<PausePoint>) -> (Self, Option<Gate>) {
        let (client, name, seed) = database().await;
        let agent = ready_conversation_fixture(&seed, "retry-race").await;
        let store = seed
            .enable_agent_ownership("manager-a".into())
            .await
            .unwrap()
            .with_ownership_retry_hints(true);
        store.fixture_agent_placement(&agent).await;
        let manager = OwnershipCoordinator::register(
            store.agent_ownership.as_ref().unwrap().clone(),
            member("manager-a"),
        )
        .await
        .unwrap();
        let authority = manager.acquire(&agent.id).await.unwrap().unwrap();
        let (writer, gate) = match point {
            Some(point) => {
                let (observed_client, gate) = monitored_client(point).await;
                let writer = MongoSandboxStore::open(&observed_client, &name)
                    .await
                    .unwrap()
                    .enable_agent_ownership("manager-a".into())
                    .await
                    .unwrap();
                (writer, Some(gate))
            }
            None => (store.clone(), None),
        };
        let now = SystemTime::now();
        let candidate = AgentConnectionRecoveryCandidate::from_agent(&agent).unwrap();
        let ConnectionRetryAdmission::Due(observed) = authority
            .run(store.admit_connection_retry(&candidate, now))
            .await
            .unwrap()
            .unwrap()
        else {
            panic!("the retained Agent must be eligible for the original observation");
        };
        assert!(observed.parents_ready);
        (
            Self {
                client,
                name,
                store,
                writer,
                agent,
                authority,
                candidate,
                observed: Arc::new(observed),
                now,
            },
            gate,
        )
    }

    fn spawn_write(&self) -> JoinHandle<bool> {
        let store = self.writer.clone();
        let observed = self.observed.clone();
        let now = self.now;
        tokio::spawn(async move {
            store
                .record_connection_retry(
                    &observed,
                    ConnectionRetryRefusal::RuntimeUnavailable,
                    now,
                    DELAY,
                )
                .await
                .unwrap()
        })
    }

    async fn fence_values(&self) -> [i64; 5] {
        let ownership = self.store.agent_ownership.as_ref().unwrap();
        let rows = [
            (
                &ownership.members,
                self.authority.token.instance_id.as_str(),
                "effect_revision",
            ),
            (&ownership.owners, self.agent.id.as_str(), "effect_revision"),
            (
                &self.store.sandboxes,
                self.agent.sandbox_id.as_str(),
                "runtime_writer_claim_fence",
            ),
            (
                &self.store.workspaces,
                self.agent.workspace_id.as_str(),
                "runtime_writer_claim_fence",
            ),
            (
                &self.store.worktrees,
                self.agent.worktree_id.as_str(),
                "runtime_writer_claim_fence",
            ),
        ];
        let mut values = [0; 5];
        for ((collection, id, field), value) in rows.into_iter().zip(&mut values) {
            let row = collection
                .find_one(doc! {"_id": id})
                .await
                .unwrap()
                .unwrap();
            if row.contains_key(field) {
                *value = row.get_i64(field).unwrap();
            }
        }
        values
    }

    async fn assert_held(&self) {
        assert!(matches!(
            self.authority
                .run(self.store.admit_connection_retry(&self.candidate, self.now))
                .await
                .unwrap()
                .unwrap(),
            ConnectionRetryAdmission::PacedUntil(_)
        ));
        assert!(self
            .store
            .agents
            .find_one(doc! {"_id": self.agent.id.as_str()})
            .await
            .unwrap()
            .unwrap()
            .contains_key(RETRY));
    }

    async fn assert_persisted_hint_readback(&self) {
        let agent = &self.agent;
        let parent = self
            .store
            .get_sandbox(&agent.sandbox_id)
            .await
            .unwrap()
            .unwrap();
        let runtime = parent.runtime.unwrap();
        let observed_at = DateTime::from_system_time(self.now);
        let until = DateTime::from_system_time(self.now + DELAY);
        let filter = doc! {"_id": agent.id.as_str()};
        let before = self
            .store
            .agents
            .find_one(filter.clone())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            self.store.preflight(&agent.id).await,
            AdvisoryDecision::Proceed
        );
        let hint = doc! {
            "version": 1_i64,
            "observation": "d".repeat(64),
            "reason": "capability_missing",
            "key": {
                "owner": agent.owner.as_str(),
                "sandbox": agent.sandbox_id.as_str(),
                "workspace": agent.workspace_id.as_str(),
                "worktree": agent.worktree_id.as_str(),
                "conversation": agent.conversation.conversation_id.as_deref().unwrap(),
                "generation": i64::try_from(agent.conversation.runtime_generation.unwrap()).unwrap(),
                "ready_at": &agent.work.ready_at,
                "attempts": i64::from(agent.work.attempts),
                "command_generation": i64::try_from(crate::store::agent_failure_pacing::command_generation(&before).unwrap()).unwrap(),
                "runtime_id": runtime.runtime_id,
                "boot_id": runtime.boot_id,
                "runtime_version": runtime.runtime_version,
                "provision_generation": runtime.provision_generation.map(|generation| i64::try_from(generation).unwrap()),
                "bound_at": runtime.bound_at,
                "high_water": i64::try_from(parent.lifecycle.runtime_generation_high_water).unwrap(),
            },
            "owner_protocol": i64::from(OWNER_PROTOCOL_VERSION),
            "receiver_lease_ms": i64::try_from(RECEIVER_LEASE_MS).unwrap(),
            "retry_classifier_version": 1_i64,
            "observed_at": observed_at,
            "until": until,
            "owner_epoch": i64::try_from(self.authority.token.epoch).unwrap(),
            "claimed_revision": i64::try_from(agent.revision).unwrap(),
        };
        let seeded = self
            .store
            .agents
            .update_one(filter.clone(), doc! {"$set": {(HINT): hint}})
            .await
            .unwrap();
        assert_eq!(seeded.modified_count, 1);
        assert_eq!(
            self.store.preflight(&agent.id).await,
            AdvisoryDecision::Hold
        );
        let after = self.store.agents.find_one(filter).await.unwrap().unwrap();
        assert_eq!(after.get(RETRY), before.get(RETRY));
    }
}

async fn assert_unwritten(store: &MongoSandboxStore, agent: &Agent) {
    let row = store
        .agents
        .find_one(doc! {"_id": agent.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert!(!row.contains_key(RETRY));
    assert!(!row.contains_key(HINT));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn ownership_retry_hint_snapshot_read_conflicts_with_competing_runtime_and_admission_writes()
{
    for (collection, field, value) in [
        (
            "sandboxes",
            "record.runtime.runtime_id",
            Bson::String("new-runtime".into()),
        ),
        (
            "sandboxes",
            "record.runtime.boot_id",
            Bson::String("new-boot".into()),
        ),
        (
            "sandboxes",
            "record.runtime.runtime_version",
            Bson::String("new-version".into()),
        ),
        (
            "sandboxes",
            "record.runtime.provision_generation",
            Bson::Int64(2),
        ),
        (
            "sandboxes",
            "record.lifecycle.runtime_generation_high_water",
            Bson::Int64(2),
        ),
        ("agents", "agent_command_admission_fence", Bson::Int64(1)),
        (
            "agents",
            "record.requested_stop_reason",
            Bson::String("sandbox_retired".into()),
        ),
        (
            "agents",
            "record.deleted_at",
            Bson::String("2026-11-18T00:00:00Z".into()),
        ),
        (
            "worktrees",
            "sandbox_id",
            Bson::String("other-sandbox".into()),
        ),
        (
            "worktrees",
            "workspace_id",
            Bson::String("other-workspace".into()),
        ),
        (
            "workspaces",
            "sandbox_id",
            Bson::String("other-sandbox".into()),
        ),
        ("workspaces", "shard_id", Bson::Null),
        ("agents", "shard_id", Bson::Null),
    ] {
        let (fixture, gate) = Fixture::new(Some(PausePoint::After("find", collection))).await;
        let gate = gate.unwrap();
        let Fixture {
            client,
            name,
            store,
            agent,
            ..
        } = &fixture;
        let (rows, id) = match collection {
            "sandboxes" => (&store.sandboxes, agent.sandbox_id.as_str()),
            "workspaces" => (&store.workspaces, agent.workspace_id.as_str()),
            "worktrees" => (&store.worktrees, agent.worktree_id.as_str()),
            "agents" => (&store.agents, agent.id.as_str()),
            _ => unreachable!(),
        };
        let value = if field == "shard_id" {
            use layer2_core::operation_keys::{sandbox_shard_id, SHARD_BUCKET_COUNT};
            let bucket = sandbox_shard_id(agent.sandbox_id.as_str());
            Bson::Int32(i32::from((bucket + 1) % SHARD_BUCKET_COUNT))
        } else {
            value
        };
        let before = fixture.fence_values().await;
        let writer = fixture.spawn_write();
        gate.arrived().await;
        // This commits after the transaction's snapshot read but before its CAS.
        let changed = rows
            .update_one(doc! {"_id": id}, doc! {"$set": {field: value}})
            .await
            .unwrap();
        assert_eq!(changed.modified_count, 1, "{field}");
        gate.resume();
        assert!(!writer.await.unwrap(), "{field}");
        assert_unwritten(store, agent).await;
        assert_eq!(fixture.fence_values().await, before, "{collection}.{field}");
        client.database(name).drop().await.unwrap();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn ownership_retry_hint_original_owner_cannot_write_after_takeover_expiry_drain_or_handoff() {
    for action in ["takeover", "expiry", "drain", "handoff"] {
        let (fixture, gate) = Fixture::new(Some(PausePoint::Before("find", MEMBERS))).await;
        let gate = gate.unwrap();
        let writer = fixture.spawn_write();
        gate.arrived().await;
        let Fixture {
            client,
            name,
            store,
            agent,
            authority,
            ..
        } = fixture;
        let ownership = store.agent_ownership.as_ref().unwrap();
        match action {
            "drain" => {
                ownership.heartbeat("manager-a", true).await.unwrap();
            }
            "handoff" => {
                ownership.release(&authority.token).await.unwrap();
            }
            "expiry" | "takeover" => {
                ownership
                    .owners
                    .update_one(
                        doc! {"_id": agent.id.as_str()},
                        doc! {"$set": {"expires_at": DateTime::from_millis(0)}},
                    )
                    .await
                    .unwrap();
                if action == "takeover" {
                    ownership.heartbeat("manager-a", true).await.unwrap();
                    let manager =
                        OwnershipCoordinator::register(ownership.clone(), member("manager-b"))
                            .await
                            .unwrap();
                    let next = manager.acquire(&agent.id).await.unwrap().unwrap();
                    assert!(next.token.epoch > authority.token.epoch);
                }
            }
            _ => unreachable!(),
        }
        gate.resume();
        assert!(!writer.await.unwrap(), "{action}");
        assert_unwritten(&store, &agent).await;
        assert_eq!(store.preflight(&agent.id).await, AdvisoryDecision::Proceed);
        client.database(&name).drop().await.unwrap();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn ownership_retry_hint_transaction_really_writes_member_owner_and_parent_fences() {
    let (fixture, _) = Fixture::new(None).await;
    let before = fixture.fence_values().await;
    assert!(fixture.spawn_write().await.unwrap());
    assert_eq!(fixture.fence_values().await, before.map(|value| value + 1));
    assert_eq!(
        fixture
            .store
            .get_agent(&fixture.agent.id)
            .await
            .unwrap()
            .as_ref(),
        Some(&fixture.agent)
    );
    fixture.assert_held().await;
    fixture.client.database(&fixture.name).drop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn ownership_retry_hint_fences_conflict_with_concurrent_authority_and_runtime_writes() {
    let (fixture, gate) = Fixture::new(Some(PausePoint::After("update", "agents"))).await;
    let gate = gate.unwrap();
    let writer = fixture.spawn_write();
    gate.arrived().await;
    let Fixture {
        client,
        name,
        store,
        agent,
        authority,
        ..
    } = &fixture;
    let ownership = store.agent_ownership.as_ref().unwrap();
    for (rows, id, field) in [
        (
            &ownership.members,
            authority.token.instance_id.as_str(),
            "effect_revision",
        ),
        (&ownership.owners, agent.id.as_str(), "effect_revision"),
        (
            &store.sandboxes,
            agent.sandbox_id.as_str(),
            "runtime_writer_claim_fence",
        ),
        (
            &store.agents,
            agent.id.as_str(),
            "agent_command_admission_fence",
        ),
    ] {
        let mut session = client.start_session().await.unwrap();
        start_transaction(&mut session).await.unwrap();
        let conflict = rows
            .update_one(doc! {"_id": id}, doc! {"$inc": {field: 1_i64}})
            .session(&mut session)
            .await
            .expect_err("retry writer must own this row's transaction write lock");
        assert!(
            conflict.contains_label("TransientTransactionError"),
            "{field}: {conflict}"
        );
        session.abort_transaction().await.unwrap();
    }
    gate.resume();
    assert!(writer.await.unwrap());
    fixture.assert_held().await;
    fixture.assert_persisted_hint_readback().await;
    client.database(name).drop().await.unwrap();
}

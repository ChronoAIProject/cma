//! A StartAgent claim records the owner epoch its inspection handoff is confirmed against.
use super::cleanup_scheduling_tests::ScopedDeleteFixture;
use super::*;
use crate::agent_manager::shard_router::DispatchRouting;
use crate::store::agent_log_segments::startup_failure::tests::configure_funding;
use crate::store::MongoSandboxStore;
use layer2_core::agent_ownership::{AgentPlacementTarget, Authority};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::store::{AgentStartupClaim, SandboxStoreError};
use layer3_adapter::owner_protocol::{OwnershipFailure, OwnershipPhase};
use mongodb::bson::{doc, Bson, Document};

const WORK_EPOCH: &str = "agent_manager_work_epoch";
const MARKER: &str = "runtime_inspection_park_v1";
const PROOF: &str = "runtime_inspection_claim_v1";

struct StartupEpoch {
    fixture: ScopedDeleteFixture,
    store: MongoSandboxStore,
    authority: Arc<Authority>,
    agent: Agent,
}

impl StartupEpoch {
    async fn new(key: &str) -> Self {
        let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set");
        let client = mongodb::Client::with_uri_str(&uri).await.unwrap();
        Self::with_client(key, client).await
    }

    async fn with_client(key: &str, client: mongodb::Client) -> Self {
        let fixture = ScopedDeleteFixture::with_client(client.clone(), None).await;
        let harness = &fixture.harness;
        configure_funding(&fixture.database, &harness.workspace.owner).await;
        let agent = harness
            .admit_with_first_message(key, Vec::new(), Some("Start under one owner"))
            .await;
        let placement = AgentPlacementTarget {
            agent_id: agent.id.clone(),
            sandbox_id: agent.sandbox_id.clone(),
        };
        let authority = fixture
            .coordinator
            .acquire_target(&placement)
            .await
            .unwrap()
            .unwrap();
        // The same multi-replica configuration production enables.
        let store = MongoSandboxStore::open(&client, fixture.database.name())
            .await
            .unwrap()
            .enable_agent_ownership(authority.token.instance_id.clone())
            .await
            .unwrap()
            .with_agent_inspection_parking(true);
        Self {
            fixture,
            store,
            authority,
            agent,
        }
    }

    fn epoch(&self) -> i64 {
        i64::try_from(self.authority.token.epoch).unwrap()
    }

    async fn claim(&self) -> AgentStartupClaim {
        let candidate = self.fixture.candidate(&self.agent.id).await;
        let routing = DispatchRouting::fixture();
        let view = routing.snapshot(tokio::time::Instant::now()).unwrap();
        let scope = view.work_scope().unwrap();
        let claimed = self
            .authority
            .run(
                self.store
                    .claim_in(&scope, &candidate, SystemTime::now(), None),
            )
            .await
            .unwrap()
            .map_err(|error| error.store_error)
            .unwrap()
            .expect("the owner claims Agent startup");
        assert_eq!(claimed.lease.op_kind, MajorOpKind::StartAgent);
        assert_eq!(claimed.receiver_epoch, Some(self.authority.token.epoch));
        claimed
    }

    async fn confirm(
        &self,
        claimed: &Agent,
        lease: &ActiveOpLease,
        binding: &RuntimeBinding,
    ) -> Result<(), SandboxStoreError> {
        self.authority
            .run(self.store.confirm_agent_inspection(claimed, lease, binding))
            .await
            .unwrap()
    }

    async fn set(&self, update: Document) {
        let agents = self.fixture.database.collection::<Document>("agents");
        let id = doc! {"_id": self.agent.id.as_str()};
        assert_eq!(
            agents.update_one(id, update).await.unwrap().matched_count,
            1
        );
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn startup_claim_confirms_inspection_under_its_owner_epoch() {
    let startup = StartupEpoch::new("startup-epoch").await;
    let claimed = startup.claim().await;
    let row = startup.fixture.row(&startup.agent.id).await;
    assert_eq!(row.get_i64(WORK_EPOCH).unwrap(), startup.epoch());
    assert_eq!(row.get(PROOF), Some(&Bson::Null));
    let binding = claimed.sandbox.runtime.clone().unwrap();
    let confirm = || startup.confirm(&claimed.agent, &claimed.lease, &binding);
    assert_eq!(confirm().await, Ok(()));

    // A claim row written without its owner epoch is the multi-replica outage.
    startup.set(doc! {"$unset": {WORK_EPOCH: ""}}).await;
    assert_eq!(confirm().await, Err(SandboxStoreError::Conflict));
    // A predecessor's or a newer claim's epoch cannot confirm this claim.
    for stale in [startup.epoch() - 1, startup.epoch() + 1] {
        startup.set(doc! {"$set": {WORK_EPOCH: stale}}).await;
        assert_eq!(confirm().await, Err(SandboxStoreError::Conflict));
    }
    startup
        .set(doc! {"$set": {WORK_EPOCH: startup.epoch()}})
        .await;
    assert_eq!(confirm().await, Ok(()));
    // Confirmation outside the owner's execution scope proves no epoch.
    assert_eq!(
        startup
            .store
            .confirm_agent_inspection(&claimed.agent, &claimed.lease, &binding)
            .await,
        Err(SandboxStoreError::Conflict)
    );
    startup.fixture.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn startup_retry_claim_confirms_parked_inspection_under_its_owner_epoch() {
    let startup = StartupEpoch::new("startup-epoch-retry").await;
    let first = startup.claim().await;
    let binding = first.sandbox.runtime.clone().unwrap();
    assert!(startup
        .store
        .park_agent_inspection(
            &startup.authority.token,
            &first.agent,
            &first.lease,
            &binding,
            OwnershipFailure::http(OwnershipPhase::Challenge, 403),
        )
        .await
        .unwrap());
    // Admit the parked retry, expire custody and erase the recorded epoch.
    startup
        .set(doc! {"$set": {
            format!("{MARKER}.retry"): true,
            "op_lease.lease_until_ms": 0_i64,
            WORK_EPOCH: 0_i64,
        }})
        .await;

    let retry = startup.claim().await;
    assert_eq!(retry.lease.op_id, first.lease.op_id);
    assert_eq!(retry.lease.op_fence, first.lease.op_fence + 1);
    let row = startup.fixture.row(&startup.agent.id).await;
    assert_eq!(row.get_i64(WORK_EPOCH).unwrap(), startup.epoch());
    let marker = row.get_document(MARKER).unwrap();
    let proof = row.get_document(PROOF).unwrap();
    assert!(marker.get_bool("retry_claimed").unwrap());
    assert_eq!(marker.get("id"), proof.get("id"));

    assert_eq!(
        startup.confirm(&first.agent, &first.lease, &binding).await,
        Err(SandboxStoreError::Conflict)
    );
    startup
        .confirm(&retry.agent, &retry.lease, &binding)
        .await
        .unwrap();
    assert!(startup
        .fixture
        .row(&startup.agent.id)
        .await
        .get_document(MARKER)
        .unwrap()
        .get_bool("inspection_confirmed")
        .unwrap());
    startup.fixture.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable failpoint-enabled Mongo via CHRONO_TEST_MONGODB_FAILPOINT_URI"]
async fn inspection_park_and_confirmation_read_the_original_commit_time() {
    use mongodb::{
        bson::Timestamp,
        event::{command::CommandEvent, EventHandler},
        options::ClientOptions,
        Client,
    };
    use std::sync::Mutex;

    let app = format!(
        "startup-inspection-reconcile-{}",
        uuid::Uuid::new_v4().simple()
    );
    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap();
    let mut options = ClientOptions::parse(uri).await.unwrap();
    options.app_name = Some(app.clone());
    let commit_times = Arc::new(Mutex::new(Vec::<Timestamp>::new()));
    let reads = Arc::new(Mutex::new(Vec::<Document>::new()));
    let (commits, readbacks) = (commit_times.clone(), reads.clone());
    options.command_event_handler = Some(EventHandler::callback(move |event| match event {
        CommandEvent::Succeeded(event)
            if event.command_name == "commitTransaction"
                && event.reply.contains_key("writeConcernError") =>
        {
            commits
                .lock()
                .unwrap()
                .push(event.reply.get_timestamp("operationTime").unwrap());
        }
        CommandEvent::Started(event) if event.command.get_str("find").ok() == Some("agents") => {
            let Ok(filter) = event.command.get_document("filter") else {
                return;
            };
            let is_park = filter.contains_key("runtime_inspection_park_v1.id");
            let is_confirmation = filter
                .get_document(MARKER)
                .is_ok_and(|marker| matches!(marker.get_bool("inspection_confirmed"), Ok(true)));
            if is_park || is_confirmation {
                let concern = event
                    .command
                    .get_document("readConcern")
                    .cloned()
                    .unwrap_or_default();
                readbacks.lock().unwrap().push(concern);
            }
        }
        _ => {}
    }));
    let client = Client::with_options(options).unwrap();
    let admin = client.database("admin");
    let startup = StartupEpoch::with_client("startup-inspection-unknown-commit", client).await;
    let first = startup.claim().await;
    let binding = first.sandbox.runtime.clone().unwrap();

    let assert_readback = |commit_applied| {
        let readbacks = std::mem::take(&mut *reads.lock().unwrap());
        let [concern] = readbacks.as_slice() else {
            panic!("expected the original write's one readback, got {readbacks:?}");
        };
        assert_eq!(concern.get_str("level").unwrap(), "majority");
        let after = concern.get_timestamp("afterClusterTime").unwrap();
        let commits = std::mem::take(&mut *commit_times.lock().unwrap());
        if commit_applied {
            assert!(
                after
                    >= commits
                        .into_iter()
                        .max()
                        .expect("applied unknown commit replied")
            );
        } else {
            assert!(commits.is_empty());
        }
    };

    let set_failpoint = |applied| {
        let admin = admin.clone();
        let app = app.clone();
        async move {
            let mut data = if applied {
                doc! {"writeConcernError": {
                    "code": 50_i32, "codeName": "MaxTimeMSExpired",
                    "errmsg": "injected inspection commit acknowledgement loss",
                }}
            } else {
                doc! {"errorCode": 50_i32, "errorLabels": ["UnknownTransactionCommitResult"]}
            };
            data.insert("appName", app);
            data.insert("failCommands", vec!["commitTransaction"]);
            admin
                .run_command(doc! {
                    "configureFailPoint": "failCommand", "mode": {"times": 5_i32}, "data": data
                })
                .await
                .unwrap();
        }
    };
    let clear_failpoint = || async {
        admin
            .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
            .await
            .unwrap();
    };

    reads.lock().unwrap().clear();
    set_failpoint(true).await;
    let parked = startup
        .store
        .park_agent_inspection(
            &startup.authority.token,
            &first.agent,
            &first.lease,
            &binding,
            OwnershipFailure::http(OwnershipPhase::Challenge, 403),
        )
        .await;
    clear_failpoint().await;
    assert_eq!(parked, Ok(true));
    assert_readback(true);

    startup
        .set(doc! {"$set": {
            format!("{MARKER}.retry"): true,
            "op_lease.lease_until_ms": 0_i64,
            WORK_EPOCH: 0_i64,
        }})
        .await;
    let retry = startup.claim().await;
    assert_eq!(retry.lease.op_id, first.lease.op_id);
    assert!(retry.lease.op_fence > first.lease.op_fence);

    for applied in [false, true] {
        reads.lock().unwrap().clear();
        set_failpoint(applied).await;
        let confirmed = startup.confirm(&retry.agent, &retry.lease, &binding).await;
        clear_failpoint().await;
        assert_readback(applied);
        if applied {
            assert_eq!(confirmed, Ok(()));
        } else {
            assert!(
                matches!(confirmed, Err(SandboxStoreError::Unavailable(detail)) if
                !detail.contains("Agent transport ownership is no longer current")),
                "a missing readback leaves the confirmation unknown"
            );
        }
        let row = startup.fixture.row(&startup.agent.id).await;
        let marker = row.get_document(MARKER).unwrap();
        assert_eq!(
            matches!(marker.get_bool("inspection_confirmed"), Ok(true)),
            applied
        );
    }
    startup.fixture.database.drop().await.unwrap();
}

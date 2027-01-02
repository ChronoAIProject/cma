use super::*;
use crate::store::{
    agent_control_transaction::restart::plan::{PinnedRestartDispatch, PINNED_RESTART_DISPATCH},
    sandbox_mongo::runtime_credit_fixture::FreshRuntimeStanding,
};
use cma_core_store::credit_standing::{CreditAdmission, CreditStart};
use layer2_core::agent_ownership::{Authority, OwnershipToken, PROTOCOL_VERSION};
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer3_adapter::{
    wire::v4::{
        AgentProcessPlan, MutationProvenance, ReopenAgent, RestartAgentPayload,
        RestartAgentRequest, RuntimeIdentity,
    },
    AgentOpenRequest, ConversationId,
};
use mongodb::{
    bson::{Bson, Document},
    options::{ReadConcern, WriteConcern},
};
use std::sync::atomic::AtomicBool;

struct PinFixture {
    claimed: Agent,
    lease: ActiveOpLease,
    request: RestartAgentRequest,
    open: AgentOpenRequest,
    authority: Arc<Authority>,
}

fn pin_authority(agent: &Agent, member: &str, epoch: u64) -> Arc<Authority> {
    Authority::new(
        OwnershipToken {
            agent_id: agent.id.clone(),
            instance_id: member.into(),
            epoch,
            protocol: PROTOCOL_VERSION,
        },
        tokio::time::Instant::now() + Duration::from_secs(120),
    )
}

impl PinFixture {
    async fn seed(store: &MongoSandboxStore) -> Self {
        let (stopped, source) = stopped_agent(store).await;
        let now = SystemTime::now();
        let mut admission = request(&stopped, &source, "pin-restart", [7; 32]);
        admission.requested_at = layer2_core::rfc3339_at(now);
        store.schedule_agent_restart(admission).await.unwrap();
        let member = "restart-pin-worker";
        let claimed = cancellation::claim_restart(store, &stopped, member, 1, now).await;
        let lease = claimed.operation_lease().unwrap().clone();
        let authority = pin_authority(&claimed, member, 1);
        let sandbox = store
            .get_sandbox(&claimed.sandbox_id)
            .await
            .unwrap()
            .unwrap();
        let worktree = store
            .get_worktree(&claimed.worktree_id)
            .await
            .unwrap()
            .unwrap();
        let effect = lease
            .effect_keys(claimed.id.as_str())
            .supervisor_operation_key("restart_agent");
        let open = AgentOpenRequest::new(
            effect.as_str(),
            crate::sandbox::runtime_options(&claimed, &sandbox, &worktree),
            Some(source.conversation_id.clone()),
        );
        let launch = layer3_adapter::codex::render_launch(&open).unwrap();
        let runtime = source.runtime();
        let request = RestartAgentRequest::new_v4(
            lease.op_fence,
            RestartAgentPayload {
                rt_op_id: effect.to_string(),
                agent: ReopenAgent {
                    agent_id: launch.agent_id,
                    conversation_id: ConversationId::new(source.conversation_id.clone()),
                    cwd: launch.cwd,
                    home: launch.home,
                    launch: AgentProcessPlan {
                        program: launch.program,
                        args: launch.args,
                        env: launch.env,
                    },
                },
            },
            MutationProvenance {
                originating_fence: lease.originating_fence(),
                runtime: RuntimeIdentity {
                    sandbox_id: runtime.sandbox_id.to_string(),
                    generation: runtime.generation,
                    home_identity: runtime.home_identity.clone(),
                    boot_id: runtime.boot_id.clone(),
                },
                workspace_id: Some(claimed.workspace_id.to_string()),
            },
        );
        Self {
            claimed,
            lease,
            request,
            open,
            authority,
        }
    }

    async fn pin(
        &self,
        store: &MongoSandboxStore,
        request: RestartAgentRequest,
    ) -> Result<Option<PinnedRestartDispatch>, SandboxStoreError> {
        self.authority
            .run(store.pin_scoped_restart_dispatch(
                &self.claimed,
                &self.lease,
                request,
                self.open.clone(),
            ))
            .await
            .unwrap()
    }

    async fn raw_pin(&self, store: &MongoSandboxStore) -> Option<Bson> {
        store
            .agents
            .find_one(doc! {"_id": self.claimed.id.as_str()})
            .read_concern(ReadConcern::majority())
            .await
            .unwrap()
            .unwrap()
            .remove(PINNED_RESTART_DISPATCH)
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn restart_pin_checks_cached_credit_before_fresh_identity_and_skips_replay() {
    let (client, name) = database("restart_pin_credit").await;
    crate::store::MongoOperationStore::open_for_test(&client, &name)
        .await
        .unwrap();
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let fixture = PinFixture::seed(&store).await;
    let standing = Arc::new(FreshRuntimeStanding::for_start(
        CreditStart::Ordinary,
        CreditAdmission::Restricted,
    ));
    store.install_credit_standing(standing.clone()).unwrap();

    let mut wrong = fixture.request.clone();
    wrong.request.agent.conversation_id = ConversationId::new("different-conversation");
    assert_eq!(
        fixture.pin(&store, wrong.clone()).await,
        Err(SandboxStoreError::CreditRestricted),
    );
    assert_eq!(
        standing.calls(),
        [("session", fixture.claimed.owner.clone())]
    );
    assert!(fixture.raw_pin(&store).await.is_none());

    standing.set(CreditAdmission::Allowed);
    assert_eq!(
        fixture.pin(&store, wrong).await,
        Err(SandboxStoreError::Conflict)
    );
    assert!(fixture.raw_pin(&store).await.is_none());
    let exact = fixture
        .pin(&store, fixture.request.clone())
        .await
        .unwrap()
        .unwrap();
    let credit_reads = standing.calls();
    assert_eq!(
        credit_reads,
        vec![("session", fixture.claimed.owner.clone()); 3]
    );

    standing.set(CreditAdmission::Restricted);
    assert_eq!(
        fixture.pin(&store, fixture.request.clone()).await.unwrap(),
        Some(exact.clone()),
    );
    assert_eq!(standing.calls(), credit_reads);

    let mut changed = exact;
    let changed_digit = if changed.payload_sha256.starts_with('0') {
        "1"
    } else {
        "0"
    };
    changed.payload_sha256.replace_range(..1, changed_digit);
    let changed = mongodb::bson::serialize_to_bson(&changed).unwrap();
    let installed = store
        .agents
        .update_one(
            doc! {"_id": fixture.claimed.id.as_str()},
            doc! {"$set": {(PINNED_RESTART_DISPATCH): changed.clone()}},
        )
        .await
        .unwrap();
    assert_eq!(installed.modified_count, 1);
    assert_eq!(
        fixture.pin(&store, fixture.request.clone()).await,
        Err(SandboxStoreError::Conflict),
    );
    assert_eq!(fixture.raw_pin(&store).await, Some(changed));
    assert_eq!(standing.calls(), credit_reads);
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a failpoint-enabled replica set"]
async fn restart_pin_lost_commit_requires_raw_current_fence_and_no_predecessor_stream() {
    for replace_with_array in [false, true] {
        Box::pin(check_lost_pin_reply(replace_with_array)).await;
    }
}

async fn check_lost_pin_reply(replace_with_array: bool) {
    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap();
    let name = format!(
        "restart_pin_reply_{}_{}",
        std::process::id(),
        DATABASE_SEQUENCE.fetch_add(1, Ordering::Relaxed),
    );
    let writer = Client::with_uri_str(&uri).await.unwrap();
    let admin = writer.database("admin");
    let database = writer.database(&name);
    crate::store::migrations::prepare_bindings_for_test(&database).await;
    crate::store::MongoOperationStore::open_for_test(&writer, &name)
        .await
        .unwrap();
    let mut options = ClientOptions::parse(&uri).await.unwrap();
    options.app_name = Some(name.clone());
    let exact_reads = Arc::new(AtomicU64::new(0));
    let uncertain = Arc::new(AtomicU64::new(0));
    let armed = Arc::new(AtomicBool::new(false));
    let agents = database.collection::<Document>(AGENTS);
    let seen = exact_reads.clone();
    let commits = uncertain.clone();
    let watch = armed.clone();
    let commit_time = std::sync::Mutex::new(None);
    options.command_event_handler = Some(EventHandler::async_callback(move |event| {
        let witness = match event {
            CommandEvent::Succeeded(event)
                if event.command_name == "commitTransaction"
                    && event.reply.get_document("writeConcernError").is_ok() =>
            {
                let mut anchor = commit_time.lock().unwrap();
                *anchor = (*anchor).max(event.reply.get_timestamp("operationTime").ok());
                commits.fetch_add(1, Ordering::SeqCst);
                None
            }
            CommandEvent::Started(event)
                if event.command.get_str("find").ok() == Some(AGENTS)
                    && event
                        .command
                        .get_document("readConcern")
                        .and_then(|concern| concern.get_str("level"))
                        .ok()
                        == Some("majority") =>
            {
                let witness = event
                    .command
                    .get_document("filter")
                    .ok()
                    .and_then(|filter| {
                        Some((
                            filter.get_str("_id").ok()?.to_owned(),
                            filter.get(PINNED_RESTART_DISPATCH)?.clone(),
                        ))
                    });
                if witness.is_some() && watch.load(Ordering::SeqCst) {
                    let at = commit_time.lock().unwrap().expect("commit reply operationTime");
                    let after = event.command.get_document("readConcern").unwrap()
                        .get_timestamp("afterClusterTime").expect("pin readback causal bound");
                    assert!(after >= at);
                }
                witness
            }
            _ => None,
        };
        let replace = watch.load(Ordering::SeqCst) && witness.is_some();
        if replace {
            seen.fetch_add(1, Ordering::SeqCst);
        }
        let agents = agents.clone();
        Box::pin(async move {
            if let Some((agent, pin)) = witness.filter(|_| replace && replace_with_array) {
                // MongoDB document equality can match an array element. The
                // exact returned postimage must still be the raw pinned document.
                let result = agents
                    .update_one(
                        doc! {"_id": agent, (PINNED_RESTART_DISPATCH): &pin},
                        doc! {"$set": {(PINNED_RESTART_DISPATCH): [pin]}},
                    )
                    .write_concern(WriteConcern::majority())
                    .await
                    .unwrap();
                assert_eq!(result.modified_count, 1);
            }
        })
    }));
    let client = Client::with_options(options).unwrap();
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let mut fixture = PinFixture::seed(&store).await;
    let mut previous = fixture
        .pin(&store, fixture.request.clone())
        .await
        .unwrap()
        .unwrap();
    previous.stream_id = Some(uuid::Uuid::from_u128(17));
    let old_pin = mongodb::bson::serialize_to_bson(&previous).unwrap();
    let installed = store
        .agents
        .update_one(
            doc! {"_id": fixture.claimed.id.as_str()},
            doc! {"$set": {(PINNED_RESTART_DISPATCH): old_pin.clone()}},
        )
        .await
        .unwrap();
    assert_eq!(installed.modified_count, 1);
    assert_eq!(fixture.raw_pin(&store).await, Some(old_pin));

    let expired = store
        .agents
        .update_one(
            doc! {"_id": fixture.claimed.id.as_str()},
            doc! {"$set": {"op_lease.lease_until_ms": mongodb::bson::DateTime::now().timestamp_millis() - 1}},
        )
        .await
        .unwrap();
    assert_eq!(expired.modified_count, 1);
    let replacement = "restart-pin-replacement";
    fixture.claimed =
        cancellation::claim_restart(&store, &fixture.claimed, replacement, 2, SystemTime::now())
            .await;
    let lease = fixture.claimed.operation_lease().unwrap().clone();
    assert_eq!(lease.originating_fence(), fixture.lease.originating_fence());
    assert!(lease.op_fence > previous.write_fence);
    fixture.request.authority_fence = lease.op_fence;
    fixture.lease = lease;
    fixture.authority = pin_authority(&fixture.claimed, replacement, 2);

    armed.store(true, Ordering::SeqCst);
    admin
        .run_command(doc! {
            "configureFailPoint": "failCommand",
            "mode": {"times": 5_i32},
            "data": {
                "failCommands": ["commitTransaction"], "appName": &name,
                "writeConcernError": {
                    "code": 50_i32, "codeName": "MaxTimeMSExpired",
                    "errmsg": "injected ambiguous Restart pin commit",
                },
            },
        })
        .await
        .unwrap();
    let result = fixture.pin(&store, fixture.request.clone()).await;
    admin
        .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
        .await
        .unwrap();
    armed.store(false, Ordering::SeqCst);
    assert_eq!(uncertain.load(Ordering::SeqCst), 5);
    assert_eq!(exact_reads.load(Ordering::SeqCst), 1);

    previous.write_fence = fixture.lease.op_fence;
    previous.stream_id = None;
    let confirmed = mongodb::bson::serialize_to_bson(&previous).unwrap();
    assert!(!confirmed.as_document().unwrap().contains_key("stream_id"));
    if replace_with_array {
        let equality_match = store
            .agents
            .find_one(doc! {
                "_id": fixture.claimed.id.as_str(),
                (PINNED_RESTART_DISPATCH): &confirmed,
            })
            .read_concern(ReadConcern::majority())
            .await
            .unwrap();
        assert!(equality_match.is_some());
        assert!(matches!(result, Err(SandboxStoreError::Unavailable(_))));
        assert_eq!(
            fixture.raw_pin(&store).await,
            Some(Bson::Array(vec![confirmed]))
        );
    } else {
        assert_eq!(result.unwrap(), Some(previous));
        assert_eq!(fixture.raw_pin(&store).await, Some(confirmed));
    }
    database.drop().await.unwrap();
}

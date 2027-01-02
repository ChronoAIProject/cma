use super::*;
use crate::store::agent_admission::mongo_integration_tests::{
    c3b_idle_startup_fixture, c3b_startup_fixture,
};
use crate::store::agent_ownership::{MEMBERS, OWNERS};
use crate::store::sandbox_mongo::start_transaction;
use cma_am_mongo_primitives::guarded::TransitionOutcome;
use layer2_core::agent_ownership::{
    Member, OwnershipCoordinator, ScopedCandidate, WorkScope, PROTOCOL_VERSION,
};
use layer2_core::sandbox::store::AgentStartupClaim;
use mongodb::{event::command::CommandEvent, event::EventHandler, options::ClientOptions, Client};
use std::{
    sync::{mpsc, Arc, Mutex},
    time::{Duration, SystemTime},
};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires CHRONO_TEST_MONGODB_URI and CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn startup_claim_and_renewal_reconcile_exact_lost_acknowledgements() {
    let (client, database, initial, admission) =
        c3b_idle_startup_fixture("startup_custody_unknown_commit").await;
    let agent = initial
        .get_agent(&admission.agent_id)
        .await
        .unwrap()
        .unwrap();
    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap();
    let app = format!("{database}_custody_ack");
    let commands = Arc::new(Mutex::new(Vec::new()));
    let observed = Arc::clone(&commands);
    let agents = initial.agents.name().to_owned();
    let mut options = ClientOptions::parse(&uri).await.unwrap();
    options.app_name = Some(app.clone());
    options.command_event_handler = Some(EventHandler::callback(move |event| match event {
        CommandEvent::Started(event)
            if event.command_name == "find"
                && event.command.get_str("find").ok() == Some(agents.as_str()) =>
        {
            observed.lock().unwrap().push((false, event.command));
        }
        CommandEvent::Succeeded(event) if event.command_name == "commitTransaction" => {
            observed.lock().unwrap().push((true, event.reply));
        }
        _ => {}
    }));
    let failing_client = Client::with_options(options).unwrap();
    let store = MongoSandboxStore::audit_handles(&failing_client, &database);
    let admin = failing_client.database("admin");
    let lose_ack = || {
        admin.run_command(doc! {
            "configureFailPoint": "failCommand", "mode": {"times": 10_i32},
            "data": {
                "failCommands": ["commitTransaction"], "appName": &app,
                "writeConcernError": {"code": 50_i32, "codeName": "MaxTimeMSExpired",
                    "errmsg": "injected startup custody commit acknowledgement loss"},
            },
        })
    };
    let clear = || admin.run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"});

    lose_ack().await.unwrap();
    let claim = scoped_claim(&store, &agent).await;
    clear().await.unwrap();
    let claim = claim.unwrap().unwrap();
    let id = doc! {"_id": agent.id.as_str()};
    let claimed = initial.agents.find_one(id.clone()).await.unwrap().unwrap();
    assert_eq!(claimed.get_i64("agent_startup_claim_revision").unwrap(), 1);
    let claimed_lease = mongodb::bson::serialize_to_document(&claim.lease).unwrap();
    assert_eq!(claimed.get_document("op_lease").unwrap(), &claimed_lease);

    lose_ack().await.unwrap();
    let renewed = store.startup_custody(&claim, Some(&claim.lease)).await;
    clear().await.unwrap();
    let renewed = renewed.unwrap().unwrap();
    let row = initial.agents.find_one(id).await.unwrap().unwrap();
    assert_eq!(row.get_i64("agent_startup_claim_revision").unwrap(), 2);
    assert_eq!(renewed.op_id, claim.lease.op_id);
    assert_eq!(renewed.op_fence, claim.lease.op_fence);
    assert_eq!(renewed.originating_fence(), claim.lease.originating_fence());
    assert_eq!(renewed.deadline_at_ms, claim.lease.deadline_at_ms);
    assert_eq!(renewed.owner_member, claim.lease.owner_member);
    assert_eq!(row.get_str("status").unwrap(), "starting");
    assert!(row.get_document("startup_ready_receipt").is_err());

    let commands = commands.lock().unwrap();
    let postimages = commands
        .iter()
        .enumerate()
        .filter_map(|(index, (commit, command))| {
            if *commit {
                return None;
            }
            let filter = command.get_document("filter").ok()?;
            filter.get_document("op_lease").ok()?;
            let concern = command.get_document("readConcern").unwrap();
            assert_eq!(concern.get_str("level").unwrap(), "majority");
            let time = concern.get_timestamp("afterClusterTime").unwrap();
            let commit_time = commands[..index]
                .iter()
                .rev()
                .find_map(|(commit, reply)| {
                    commit
                        .then(|| reply.get_timestamp("operationTime").ok())
                        .flatten()
                })
                .expect("readback follows a commit with a server operation time");
            assert!(time >= commit_time);
            Some(filter.clone())
        })
        .collect::<Vec<_>>();
    assert_eq!(postimages.len(), 2);
    for (postimage, lease) in postimages.iter().zip([&claim.lease, &renewed]) {
        assert_eq!(postimage.get_str("_id").unwrap(), agent.id.as_str());
        let encoded = mongodb::bson::serialize_to_document(lease).unwrap();
        assert_eq!(postimage.get_document("op_lease").unwrap(), &encoded);
        assert_eq!(
            postimage.get("startup_receiver_epoch"),
            row.get("startup_receiver_epoch")
        );
        assert_eq!(
            postimage.get_document("$expr").unwrap(),
            &doc! {
                "$gt": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}],
            }
        );
    }
    client.database(&database).drop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn owned_startup_readback_requires_current_receiver_after_the_exact_row() {
    use super::super::startup_transaction::confirm_unknown_startup;

    let (client, database, store, admission) =
        c3b_idle_startup_fixture("startup_owned_postimage").await;
    let agent = store.get_agent(&admission.agent_id).await.unwrap().unwrap();
    let store = store
        .enable_agent_ownership("fixture-manager".into())
        .await
        .unwrap();
    let coordinator = OwnershipCoordinator::register(
        store.agent_ownership.as_ref().unwrap().clone(),
        Member {
            instance_id: "fixture-manager".into(),
            relay_address: "http://fixture.invalid".into(),
            protocol: PROTOCOL_VERSION,
            draining: false,
            expires_at_ms: 0,
            owned_agents: 0,
            max_owned_agents: 8,
        },
    )
    .await
    .unwrap();
    let authority = coordinator.acquire(&agent.id).await.unwrap().unwrap();
    let claim = authority
        .run(scoped_claim(&store, &agent))
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(claim.receiver_epoch, Some(authority.token.epoch));

    let mut session = client.start_session().await.unwrap();
    assert!(store
        .agents
        .find_one(doc! {"_id": agent.id.as_str()})
        .session(&mut session)
        .await
        .unwrap()
        .is_some());
    let at = session
        .operation_time()
        .expect("fixture Agent read has a server time");
    let check = |lease, time| {
        confirm_unknown_startup(
            &store,
            Some((&claim, lease)),
            time,
            SandboxStoreError::Unavailable,
        )
    };
    assert!(authority
        .run(check(&claim.lease, Some(at)))
        .await
        .unwrap()
        .unwrap());
    assert!(!authority
        .run(check(&claim.lease, None))
        .await
        .unwrap()
        .unwrap());
    assert!(!check(&claim.lease, Some(at)).await.unwrap());
    let mut wrong = claim.lease.clone();
    wrong.owner_member = "foreign".into();
    assert!(!authority
        .run(check(&wrong, Some(at)))
        .await
        .unwrap()
        .unwrap());
    assert_eq!(
        store
            .get_agent(&agent.id)
            .await
            .unwrap()
            .unwrap()
            .operation_lease(),
        Some(&claim.lease)
    );
    client.database(&database).drop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn startup_claim_evidence_refuses_a_superseded_fence() {
    let (client, database, store, admission, command_id) =
        tokio::spawn(c3b_startup_fixture("claim_stale_fence"))
            .await
            .unwrap();
    let agent = store.get_agent(&admission.agent_id).await.unwrap().unwrap();

    let (observed, issued) = tokio::sync::oneshot::channel();
    let (resume, released) = mpsc::channel();
    let pause = Mutex::new(Some((observed, released)));
    let mut options = ClientOptions::parse(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    let agents = store.agents.name().to_owned();
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        let CommandEvent::Started(event) = event else {
            return;
        };
        if event.command.get_str("update").ok() != Some(agents.as_str())
            || !event.command.get_array("updates").is_ok_and(|updates| {
                updates.iter().any(|update| {
                    update
                        .as_document()
                        .and_then(|update| update.get_document("u").ok())
                        .and_then(|mutation| mutation.get_document("$inc").ok())
                        .is_some_and(|increment| {
                            increment.contains_key("agent_startup_claim_revision")
                        })
                })
            })
        {
            return;
        }
        if let Some((observed, released)) = pause.lock().unwrap().take() {
            observed.send(event.command).unwrap();
            released.recv_timeout(Duration::from_secs(15)).unwrap();
        }
    }));
    let claiming_client = Client::with_options(options).unwrap();
    let claiming_store = MongoSandboxStore::open(&claiming_client, &database)
        .await
        .unwrap()
        .enable_agent_ownership("fixture-manager".into())
        .await
        .unwrap();
    let coordinator = OwnershipCoordinator::register(
        claiming_store.agent_ownership.as_ref().unwrap().clone(),
        Member {
            instance_id: "fixture-manager".into(),
            relay_address: "http://fixture-manager:8080".into(),
            protocol: PROTOCOL_VERSION,
            draining: false,
            expires_at_ms: 0,
            owned_agents: 0,
            max_owned_agents: 256,
        },
    )
    .await
    .unwrap();
    let authority = coordinator.acquire(&agent.id).await.unwrap().unwrap();
    let agent_id = doc! {"_id": agent.id.as_str()};
    let before = store.agents.find_one(agent_id).await.unwrap().unwrap();
    let lease_before = before.get_document("op_lease").unwrap();
    let fence = lease_before.get_i64("op_fence").unwrap();

    let claiming_agent = agent.clone();
    let claim = tokio::spawn(async move {
        authority
            .run(scoped_claim(&claiming_store, &claiming_agent))
            .await
            .unwrap()
    });
    let command = tokio::time::timeout(Duration::from_secs(15), issued)
        .await
        .expect("startup claim did not issue its evidence write")
        .unwrap();
    let successor_expiry = mongodb::bson::DateTime::now().timestamp_millis() + 60_000;
    advance_fence(&store, &agent, fence, successor_expiry).await;
    let owned = client.database(&database);
    let members = owned.collection::<Document>(MEMBERS);
    let owners = owned.collection::<Document>(OWNERS);
    let evidence = [
        (&store.sandboxes, agent.sandbox_id.as_str()),
        (&store.workspaces, agent.workspace_id.as_str()),
        (&store.worktrees, agent.worktree_id.as_str()),
        (&store.agents, agent.id.as_str()),
        (&store.agent_commands, command_id.as_str()),
        (&members, "fixture-manager"),
        (&owners, agent.id.as_str()),
    ];
    let after_successor = read_evidence(&evidence).await;
    resume.send(()).unwrap();
    assert!(claim.await.unwrap().unwrap().is_none());

    assert_eq!(command.get_str("comment").unwrap(), "lifecycle.transition");
    let update = command.get_array("updates").unwrap()[0]
        .as_document()
        .unwrap();
    let query = update.get_document("q").unwrap();
    assert_eq!(query.get_i64("op_lease.op_fence").unwrap(), fence);
    let conditions = query.get_array("$and").unwrap();
    assert!(conditions.contains(&mongodb::bson::Bson::Document(doc! {"status": "starting"})));
    let admission_conditions = conditions
        .last()
        .unwrap()
        .as_document()
        .unwrap()
        .get_array("$and")
        .unwrap();
    assert_eq!(
        admission_conditions[1]
            .as_document()
            .unwrap()
            .get_document("op_lease")
            .unwrap(),
        lease_before,
    );

    let mut successor = before;
    let lease = successor.get_document_mut("op_lease").unwrap();
    lease.insert("op_fence", fence + 1);
    lease.insert("owner_member", "successor-manager");
    lease.insert("lease_until_ms", successor_expiry);
    assert_eq!(after_successor[3], successor);
    assert_eq!(after_successor, read_evidence(&evidence).await);
    owned.drop().await.unwrap();
    assert_stale_and_superseded().await;
    assert_increments_once_on_a_fresh_claim().await;
}

async fn assert_stale_and_superseded() {
    let (client, database, store, admission) =
        c3b_idle_startup_fixture("claim_guard_outcomes").await;
    let agent = store.get_agent(&admission.agent_id).await.unwrap().unwrap();
    let id = doc! {"_id": agent.id.as_str()};
    let initial = store.agents.find_one(id.clone()).await.unwrap().unwrap();
    let original = initial.get_document("op_lease").unwrap();
    let fence = original.get_i64("op_fence").unwrap();
    let now = layer2_core::now_rfc3339();
    let due = doc! {"work_ready_at": {"$lte": &now}};
    assert!(initial.get_str("work_ready_at").unwrap() <= now.as_str());
    let mongo_now = client
        .database("admin")
        .run_command(doc! {"hello": 1})
        .await
        .unwrap();
    let now_ms = mongo_now
        .get_datetime("localTime")
        .unwrap()
        .timestamp_millis();
    assert!(original.get_i64("lease_until_ms").unwrap() <= now_ms);
    advance_fence(&store, &agent, fence, 0).await;
    let successor = store.agents.find_one(id.clone()).await.unwrap().unwrap();
    let successor_lease = successor.get_document("op_lease").unwrap();
    assert_eq!(
        successor_lease.get_str("op_id").unwrap(),
        original.get_str("op_id").unwrap()
    );
    assert_eq!(successor_lease.get_i64("lease_until_ms").unwrap(), 0);

    let mut session = client.start_session().await.unwrap();
    start_transaction(&mut session).await.unwrap();
    assert_eq!(
        store
            .pin_startup_claim(
                &agent,
                u64::try_from(fence).unwrap(),
                original,
                due.clone(),
                &mut session
            )
            .await
            .unwrap(),
        TransitionOutcome::StaleFence,
    );
    session.commit_transaction().await.unwrap();
    assert_eq!(
        store.agents.find_one(id.clone()).await.unwrap(),
        Some(successor)
    );

    let future = layer2_core::rfc3339_at(SystemTime::now() + Duration::from_secs(60));
    assert_eq!(
        store
            .agents
            .update_one(id.clone(), doc! {"$set": {"work_ready_at": future}})
            .await
            .unwrap()
            .modified_count,
        1
    );
    let delayed = store.agents.find_one(id.clone()).await.unwrap().unwrap();
    let delayed_lease = delayed.get_document("op_lease").unwrap();
    let mut session = client.start_session().await.unwrap();
    start_transaction(&mut session).await.unwrap();
    assert_eq!(
        store
            .pin_startup_claim(
                &agent,
                u64::try_from(fence + 1).unwrap(),
                delayed_lease,
                due,
                &mut session
            )
            .await
            .unwrap(),
        TransitionOutcome::Superseded,
    );
    session.commit_transaction().await.unwrap();
    assert!(scoped_claim(&store, &agent).await.unwrap().is_none());
    assert_eq!(store.agents.find_one(id).await.unwrap(), Some(delayed));
    client.database(&database).drop().await.unwrap();
}

async fn assert_increments_once_on_a_fresh_claim() {
    let (client, database, store, admission) =
        c3b_idle_startup_fixture("claim_guard_positive").await;
    let agent = store.get_agent(&admission.agent_id).await.unwrap().unwrap();
    let id = doc! {"_id": agent.id.as_str()};
    let before = store.agents.find_one(id.clone()).await.unwrap().unwrap();
    assert!(!before.contains_key("agent_startup_claim_revision"));
    let claim = scoped_claim(&store, &agent).await.unwrap().unwrap();
    let original = before.get_document("op_lease").unwrap();
    assert_eq!(claim.lease.op_id, original.get_str("op_id").unwrap());
    assert_eq!(
        i64::try_from(claim.lease.op_fence).unwrap(),
        original.get_i64("op_fence").unwrap()
    );
    assert_eq!(claim.lease.owner_member, "fixture-manager");
    assert!(scoped_claim(&store, &agent).await.unwrap().is_none());
    let after = store.agents.find_one(id).await.unwrap().unwrap();
    assert_eq!(after.get_i64("agent_startup_claim_revision").unwrap(), 1);
    assert_eq!(
        store
            .get_agent(&agent.id)
            .await
            .unwrap()
            .unwrap()
            .operation_lease(),
        Some(&claim.lease)
    );
    client.database(&database).drop().await.unwrap();
}

pub(super) async fn scoped_claim(
    store: &MongoSandboxStore,
    agent: &Agent,
) -> Result<Option<AgentStartupClaim>, SandboxStoreError> {
    let candidate = ScopedCandidate {
        id: agent.id.clone(),
        sandbox_id: agent.sandbox_id.clone(),
        shard_id: layer2_core::sandbox_shard_id(agent.sandbox_id.as_str()),
        placement_revision: 1,
    };
    let buckets = [candidate.shard_id];
    let scope = WorkScope {
        member_instance_id: "fixture-manager",
        protocol: PROTOCOL_VERSION,
        buckets: &buckets,
        placement_revision: candidate.placement_revision,
    };
    store
        .claim_in(&scope, &candidate, SystemTime::now(), None)
        .await
        .map_err(|error| error.store_error)
}

async fn advance_fence(store: &MongoSandboxStore, agent: &Agent, fence: i64, expiry: i64) {
    assert_eq!(
        store
            .agents
            .update_one(
                doc! {"_id": agent.id.as_str(), "op_lease.op_fence": fence},
                doc! {"$set": {
                    "op_lease.op_fence": fence + 1,
                    "op_lease.owner_member": "successor-manager",
                    "op_lease.lease_until_ms": expiry,
                }},
            )
            .await
            .unwrap()
            .modified_count,
        1
    );
}

async fn read_evidence(rows: &[(&mongodb::Collection<Document>, &str)]) -> Vec<Document> {
    let mut evidence = Vec::with_capacity(rows.len());
    for (collection, id) in rows {
        evidence.push(
            collection
                .find_one(doc! {"_id": id})
                .await
                .unwrap()
                .unwrap(),
        );
    }
    evidence
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI and CHRONO_TEST_MONGODB_FAILPOINT_URI for the same disposable replica set"]
async fn startup_custody_retries_aborted_member_effect_fence() {
    let (client, database, independent, admission) =
        c3b_idle_startup_fixture("startup_member_conflict").await;
    let agent = independent
        .get_agent(&admission.agent_id)
        .await
        .unwrap()
        .unwrap();
    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap();
    let app = format!("startup-member-conflict-{}", uuid::Uuid::new_v4().simple());
    let mut options = ClientOptions::parse(uri).await.unwrap();
    options.app_name = Some(app.clone());
    let writes = std::sync::Arc::new(Mutex::new(Vec::new()));
    let recorded = writes.clone();
    options.command_event_handler = Some(EventHandler::callback(move |event| match event {
        CommandEvent::Started(event) if event.command.get_str("update").ok() == Some(MEMBERS) => {
            recorded.lock().unwrap().push(event.command);
        }
        _ => {}
    }));
    let observed = Client::with_options(options).unwrap();
    let store = MongoSandboxStore::open(&observed, &database)
        .await
        .unwrap()
        .enable_agent_ownership("fixture-manager".into())
        .await
        .unwrap();
    let coordinator = OwnershipCoordinator::register(
        store.agent_ownership.as_ref().unwrap().clone(),
        Member {
            instance_id: "fixture-manager".into(),
            relay_address: "http://fixture-manager:8080".into(),
            protocol: PROTOCOL_VERSION,
            draining: false,
            expires_at_ms: 0,
            owned_agents: 0,
            max_owned_agents: 256,
        },
    )
    .await
    .unwrap();
    let authority = coordinator.acquire(&agent.id).await.unwrap().unwrap();
    let claim = authority
        .run(scoped_claim(&store, &agent))
        .await
        .expect("live receiver authority")
        .expect("startup claim transaction")
        .expect("startup claim acquired");
    assert_eq!(claim.receiver_epoch, Some(authority.token.epoch));
    let db = client.database(&database);
    let members = db.collection::<Document>(MEMBERS);
    let owners = db.collection::<Document>(OWNERS);
    let watched = [
        (&independent.agents, agent.id.as_str()),
        (&members, "fixture-manager"),
        (&owners, agent.id.as_str()),
    ];
    let before = read_evidence(&watched).await;
    let admin = observed.database("admin");
    for (faults, expected_hits, attempts) in [(1_i32, 1_i64, 2), (4, 4, 5)] {
        writes.lock().unwrap().clear();
        let armed = admin
            .run_command(doc! {
                "configureFailPoint": "failCommand", "mode": {"times": faults},
                "data": {"appName": &app, "namespace": format!("{database}.{MEMBERS}"),
                    "failCommands": ["update"], "errorCode": 112_i32,
                    "errorLabels": ["TransientTransactionError"]},
            })
            .await
            .unwrap();
        let result = authority
            .run(store.startup_custody(&claim, None))
            .await
            .expect("live receiver authority");
        let disarmed = admin
            .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
            .await
            .unwrap();
        let count = |reply: &Document| {
            reply
                .get_i64("count")
                .unwrap_or_else(|_| i64::from(reply.get_i32("count").unwrap()))
        };
        assert_eq!(count(&disarmed) - count(&armed), expected_hits);
        assert_eq!(result, Ok(Some(claim.lease.clone())));
        assert_eq!(read_evidence(&watched).await, before);
        assert_membership_attempts(&writes.lock().unwrap(), attempts);
    }
    db.drop().await.unwrap();
}

fn assert_membership_attempts(writes: &[Document], attempts: usize) {
    assert_eq!(writes.len(), attempts);
    let mut transactions = Vec::new();
    let mut first_selector = None;
    for command in writes {
        let transaction = (
            command.get("lsid").unwrap(),
            command.get("txnNumber").unwrap(),
        );
        assert!(!transactions.contains(&transaction));
        transactions.push(transaction);
        let update = command.get_array("updates").unwrap()[0]
            .as_document()
            .unwrap();
        let selector = update.get_document("q").unwrap();
        assert_eq!(selector.get_str("_id").unwrap(), "fixture-manager");
        assert_eq!(*first_selector.get_or_insert(selector), selector);
        assert_eq!(
            update
                .get_document("u")
                .unwrap()
                .get_document("$inc")
                .unwrap(),
            &doc! {"effect_revision": 1_i64},
        );
    }
}

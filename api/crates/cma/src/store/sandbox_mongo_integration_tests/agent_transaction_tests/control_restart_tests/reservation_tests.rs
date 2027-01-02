use super::{cancellation::claim_restart, *};
use crate::sandbox::worker::fenced_timeout::RollbackCause;
use crate::store::agent_control_transaction::restart_publication::{
    RESTART_ROLLBACK_RESERVATION, RESTART_ROLLBACK_STOP,
};
use cma_am_mongo_primitives::guarded::TransitionOutcome;
use layer2_core::agent_ownership::{Authority, OwnershipToken, PROTOCOL_VERSION};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, OpExecPhase};
use mongodb::{
    bson::{Bson, Document},
    options::WriteConcern,
};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a failpoint-enabled replica set"]
async fn restart_rollback_lost_reservation_reply_requires_exact_majority_witness() {
    for replace_with_array in [false, true] {
        Box::pin(check_lost_reservation_reply(replace_with_array)).await;
    }
}

async fn check_lost_reservation_reply(replace_with_array: bool) {
    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap();
    let name = format!(
        "restart_rollback_reply_{}_{}",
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
    let agents = database.collection::<Document>(AGENTS);
    let mut options = ClientOptions::parse(&uri).await.unwrap();
    options.app_name = Some(name.clone());
    let ambiguous = Arc::new(AtomicU64::new(0));
    let reads = Arc::new(std::sync::Mutex::new(Vec::<Document>::new()));
    let commit_time = Arc::new(std::sync::Mutex::new(None));
    let events = (ambiguous.clone(), reads.clone(), agents.clone(), commit_time);
    options.command_event_handler = Some(EventHandler::async_callback(move |event| {
        let (ambiguous, reads, agents, commit_time) = events.clone();
        Box::pin(async move {
            match event {
                CommandEvent::Succeeded(event)
                    if event.command_name == "commitTransaction"
                        && event.reply.contains_key("writeConcernError") =>
                {
                    let mut anchor = commit_time.lock().unwrap();
                    *anchor = (*anchor).max(event.reply.get_timestamp("operationTime").ok());
                    ambiguous.fetch_add(1, Ordering::SeqCst);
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
                    let Ok(filter) = event.command.get_document("filter") else {
                        return;
                    };
                    let Some(witness) = filter.get(RESTART_ROLLBACK_RESERVATION) else {
                        return;
                    };
                    let at = commit_time.lock().unwrap().expect("commit reply operationTime");
                    let after = event.command.get_document("readConcern").unwrap()
                        .get_timestamp("afterClusterTime").expect("reservation readback causal bound");
                    assert!(after >= at);
                    reads.lock().unwrap().push(filter.clone());
                    if replace_with_array {
                        let update = agents
                            .update_one(
                                filter.clone(),
                                doc! {"$set": {(RESTART_ROLLBACK_RESERVATION): [witness.clone()]}},
                            )
                            .write_concern(WriteConcern::majority())
                            .await
                            .unwrap();
                        assert_eq!(update.modified_count, 1);
                        assert!(agents
                            .find_one(filter.clone())
                            .read_concern(ReadConcern::majority())
                            .await
                            .unwrap()
                            .is_some());
                    }
                }
                _ => {}
            }
        })
    }));
    let client = Client::with_options(options).unwrap();
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let (stopped, source) = stopped_agent(&store).await;
    let now = SystemTime::now();
    let mut admission = request(&stopped, &source, "rollback-reply", [13; 32]);
    admission.requested_at = layer2_core::rfc3339_at(now);
    store.schedule_agent_restart(admission).await.unwrap();

    let member = "restart-rollback-worker";
    let claimed = claim_restart(&store, &stopped, member, 1, now).await;
    let lease = claimed.operation_lease().unwrap();
    let authority = Authority::new(
        OwnershipToken {
            agent_id: claimed.id.clone(),
            instance_id: member.into(),
            epoch: 1,
            protocol: PROTOCOL_VERSION,
        },
        tokio::time::Instant::now() + Duration::from_secs(120),
    );
    let intended = doc! {
        "operation_id": &lease.op_id,
        "originating_fence": i64::try_from(lease.originating_fence()).unwrap(),
        "write_fence": i64::try_from(lease.op_fence).unwrap(),
        "authority_fence": i64::try_from(lease.op_fence + 1).unwrap(),
        "action_key": lease.effect_keys(claimed.id.as_str())
            .supervisor_operation_key(RESTART_ROLLBACK_STOP).as_str(),
    };
    admin
        .run_command(doc! {
            "configureFailPoint": "failCommand",
            "mode": {"times": 5_i32},
            "data": {
                "failCommands": ["commitTransaction"], "appName": &name,
                "writeConcernError": {
                    "code": 50_i32, "codeName": "MaxTimeMSExpired",
                    "errmsg": "injected ambiguous rollback reservation commit",
                },
            },
        })
        .await
        .unwrap();
    let result = authority
        .run(store.reserve_scoped_restart_rollback_lease(
            &claimed,
            lease,
            Some(RollbackCause::EffectRefused),
        ))
        .await;
    admin
        .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
        .await
        .unwrap();
    assert_eq!(ambiguous.load(Ordering::SeqCst), 5);
    assert_eq!(
        reads.lock().unwrap().as_slice(),
        [doc! {
            "_id": claimed.id.as_str(),
            "op_lease.op_fence": i64::try_from(lease.op_fence).unwrap(),
            "op_lease.op_id": &lease.op_id,
            "op_lease.phase": "fencing_rollback",
            RESTART_ROLLBACK_RESERVATION: intended.clone(),
        }],
    );
    let row = agents
        .find_one(doc! {"_id": claimed.id.as_str()})
        .read_concern(ReadConcern::majority())
        .await
        .unwrap()
        .unwrap();
    let retained: ActiveOpLease =
        mongodb::bson::deserialize_from_document(row.get_document("op_lease").unwrap().clone())
            .unwrap();
    let mut expected = lease.clone();
    expected.phase = OpExecPhase::FencingRollback;
    assert!(retained.lease_until_ms >= expected.lease_until_ms);
    expected.lease_until_ms = retained.lease_until_ms;
    assert_eq!(retained, expected);

    let intended = Bson::Document(intended);
    if replace_with_array {
        assert!(matches!(
            result.unwrap(),
            Err(SandboxStoreError::Unavailable(_))
        ));
        assert_eq!(
            row.get(RESTART_ROLLBACK_RESERVATION),
            Some(&Bson::Array(vec![intended])),
        );
    } else {
        assert_eq!(
            result.unwrap().unwrap(),
            (TransitionOutcome::Applied, Some(retained))
        );
        assert_eq!(row.get(RESTART_ROLLBACK_RESERVATION), Some(&intended));
    }
    database.drop().await.unwrap();
}

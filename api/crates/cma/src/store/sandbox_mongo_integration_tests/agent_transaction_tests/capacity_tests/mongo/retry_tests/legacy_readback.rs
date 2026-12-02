use super::*;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn legacy_retry_reconciles_committed_reply_using_exact_history() {
    use crate::store::agent_control_transaction::legacy_publication_matches;
    use crate::store::agent_log_codec::turn_log_document;
    use crate::store::agent_log_integrity::parse_integrity;
    use mongodb::options::ReadConcern;
    use sha2::{Digest, Sha256};

    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap();
    let app = format!("retry-receipt-{}", uuid::Uuid::new_v4());
    let mut options = ClientOptions::parse(&uri).await.unwrap();
    options.app_name = Some(app.clone());
    let client = Client::with_options(options).unwrap();
    let admin = Client::with_uri_str(uri).await.unwrap();
    let name = format!("cma_retry_receipt_{}", uuid::Uuid::new_v4().simple());
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let ready = ready_conversation_fixture(&store, "retry_receipt").await;
    retain_native_home(&store, &ready).await;
    let (control, claim) = begin_retry(&store, &ready).await;
    let (agent, _, _, _, lease) = &claim;
    let tail = store
        .agent_log_entry(&agent.id, agent.conversation.last_seq)
        .await
        .unwrap()
        .unwrap();
    let original_history = fingerprint(&store, &agent.id, tail.seq).await;
    let failpoint = admin.database("admin").run_command(doc! {
        "configureFailPoint":"failCommand", "mode":{"times":5},
        "data":{"failCommands":["commitTransaction"], "appName":app,
            "writeConcernError":{"code":50,"codeName":"MaxTimeMSExpired","errmsg":"fixture lost retry acknowledgement"}}
    }).await.unwrap();
    let entered = failpoint
        .get_i64("count")
        .or_else(|_| failpoint.get_i32("count").map(i64::from))
        .unwrap();
    let result = control
        .authority
        .run(store.retry_scoped_agent_control(
            agent,
            lease,
            Some(&tail),
            "agent_runtime_unavailable",
            Duration::from_secs(1),
        ))
        .await
        .unwrap();
    admin
        .database("admin")
        .run_command(
            doc! {"waitForFailPoint":"failCommand","timesEntered":entered+1,"maxTimeMS":10_000},
        )
        .await
        .unwrap();
    admin
        .database("admin")
        .run_command(doc! {"configureFailPoint":"failCommand","mode":"off"})
        .await
        .unwrap();
    assert_eq!(result.unwrap(), TransitionOutcome::Applied);

    let reopened = MongoSandboxStore::open(&admin, &name).await.unwrap();
    let saved = reopened.get_agent(&agent.id).await.unwrap().unwrap();
    let expected = retry_failure(&saved, lease, "agent_runtime_unavailable");
    assert_eq!(saved.conversation.last_seq, tail.seq + 1);
    assert_eq!(saved.revision, agent.revision + 1);
    assert_eq!(saved.work.attempts, agent.work.attempts + 1);
    assert!(saved.work.ready_at > saved.updated_at);
    assert_eq!(saved.operation_lease(), Some(lease));
    assert_eq!(
        reopened.agent_log(&agent.id, tail.seq, 10).await.unwrap(),
        vec![expected.clone()]
    );
    assert_eq!(
        fingerprint(&reopened, &agent.id, tail.seq).await,
        original_history
    );
    let mut read = admin.start_session().snapshot(true).await.unwrap();
    let row = reopened
        .agents
        .find_one(doc! {"_id":agent.id.as_str()})
        .read_concern(ReadConcern::snapshot())
        .session(&mut read)
        .await
        .unwrap()
        .unwrap();
    let proof = parse_integrity(&row).unwrap().unwrap();
    let mut active_turn = agent.conversation.active_turn;
    let expected_raw = mongodb::bson::RawDocumentBuf::try_from(
        &turn_log_document(&expected, &mut active_turn).unwrap(),
    )
    .unwrap();
    let mut digest = Sha256::new();
    digest.update(b"cma.agent-log.head.v1\0");
    digest.update(expected_raw.as_bytes());
    let expected_hash: [u8; 32] = digest.finalize().into();
    assert_eq!(proof.head_hash, expected_hash);
    let expected_receipt = doc! {
        "operation_id": &lease.op_id,
        "originating_fence": i64::try_from(lease.originating_fence()).unwrap(),
        "write_fence": i64::try_from(lease.op_fence).unwrap(),
        "revision": i64::try_from(saved.revision).unwrap(),
        "tail_seq": i64::try_from(tail.seq).unwrap(),
        "tail_digest": MongoSandboxStore::agent_control_retry_tail_digest(&tail).unwrap(),
        "failure_class": "agent_runtime_unavailable",
        "published_tail_seq": i64::try_from(expected.seq).unwrap(),
        "published_tail_digest": MongoSandboxStore::agent_control_retry_tail_digest(&expected).unwrap(),
        "attempts": i64::from(saved.work.attempts), "ready_at": &saved.work.ready_at,
        "published_raw_tail_hash": Bson::Binary(mongodb::bson::Binary {
            subtype: mongodb::bson::spec::BinarySubtype::Generic,
            bytes: expected_hash.to_vec(),
        }),
    };
    assert_eq!(
        row.get_document("agent_control_retry").unwrap(),
        &expected_receipt
    );
    assert!(
        legacy_publication_matches(&reopened, &saved, &row, Some(&expected), &mut read)
            .await
            .unwrap()
    );
    assert!(
        !legacy_publication_matches(&reopened, &saved, &row, Some(&tail), &mut read)
            .await
            .unwrap()
    );
    drop(read);
    assert_eq!(reopened.get_agent(&agent.id).await.unwrap(), Some(saved));
    admin.database(&name).drop().await.unwrap();
}

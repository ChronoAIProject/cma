use super::*;
use axum::body::to_bytes;
use std::sync::mpsc;
use std::time::Duration;

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn legacy_answer_proof_schema_requires_explicit_preparation_and_rejects_drift() {
    let (client, name) = database("legacy_answer_schema").await;
    let db = client.database(&name);
    let pending = legacy_answer_proofs::inspect(&db).await.unwrap();
    let [(collection, index)] = pending.as_slice() else {
        panic!("expected the additive proof index");
    };
    assert_eq!(*collection, legacy_answer::COLLECTION);
    assert!(db.list_collection_names().await.unwrap().is_empty());
    assert!(legacy_answer_proofs::create(&db, index.clone())
        .await
        .unwrap());
    assert!(legacy_answer_proofs::inspect(&db).await.unwrap().is_empty());
    db.run_command(
        doc! {"createIndexes": legacy_answer::COLLECTION, "indexes": [
            {"name": "unexpected_proof_ttl", "key": {"expires": 1}, "expireAfterSeconds": 60}
        ]},
    )
    .await
    .unwrap();
    assert_eq!(
        legacy_answer_proofs::inspect(&db).await.unwrap_err(),
        "legacy answer proof index drift"
    );
    db.drop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a disposable MongoDB replica set"]
async fn prepared_download_rechecks_conversation_access_after_reading_evidence() {
    let span = 133;
    let (reached, entered) = tokio::sync::oneshot::channel();
    let (resume, wait) = mpsc::channel();
    let pause = Arc::new(Mutex::new(None));
    let observer = Arc::clone(&pause);
    let fixture = Arc::new(
        Fixture::with_log_observer(span, 129, 0, move |sequence| {
            if sequence != (START + span) as i64 {
                return;
            }
            let barrier: Option<(tokio::sync::oneshot::Sender<()>, mpsc::Receiver<()>)> =
                observer.lock().unwrap().take();
            if let Some((reached, wait)) = barrier {
                reached.send(()).unwrap();
                wait.recv_timeout(Duration::from_secs(10)).unwrap();
            }
        })
        .await,
    );
    fixture.prepare().await;
    let owner = fixture.agent.owner.clone();
    let (status, list) = fixture.request(owner.clone()).await;
    fixture.assert_one_reference(status, &list);
    let delivery = list["items"][0]["id"].as_str().unwrap();
    let suffix = format!("/{delivery}/download");
    *pause.lock().unwrap() = Some((reached, wait));
    let in_flight = {
        let fixture = fixture.clone();
        tokio::spawn(async move { fixture.get(owner, &suffix).await })
    };
    tokio::time::timeout(Duration::from_secs(10), entered)
        .await
        .unwrap()
        .unwrap();
    let (writer, _) = database("legacy_answer_revoke").await;
    writer
        .database(&fixture.name)
        .collection::<Document>("agents")
        .update_one(
            doc! {"_id": fixture.agent.id.as_str()},
            doc! {"$pull": {"record.capabilities": "conversation"}},
        )
        .await
        .unwrap();
    resume.send(()).unwrap();
    let response = in_flight.await.unwrap();
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
    let problem: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(problem["code"], "agent_capability_unsupported");
    Arc::into_inner(fixture).unwrap().cleanup().await;
}

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn prepared_legacy_answer_requires_the_original_agent_incarnation() {
    let fixture = Fixture::new(133, 129, 0).await;
    fixture.prepare().await;
    let (status, list) = fixture.request(fixture.agent.owner.clone()).await;
    fixture.assert_one_reference(status, &list);

    // Keep the public identifier and log but replace the incarnation.
    fixture
        .store
        .agents
        .update_one(
            doc! {"_id": fixture.agent.id.as_str()},
            doc! {"$set": {"record.created_at": "2026-10-01T00:00:00Z"}},
        )
        .await
        .unwrap();
    assert!(matches!(
        fixture
            .store
            .agent_log_prepared_answer(&fixture.agent, fixture.answer)
            .await,
        Err(SandboxStoreError::SequenceConflict)
    ));
    let (status, problem) = fixture.request(fixture.agent.owner.clone()).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(problem["code"], "answer_preparation_required");
    assert!(problem.get("items").is_none());
    fixture.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn legacy_answer_preparation_refuses_damaged_or_nonfinal_turns() {
    let fixture = Fixture::new(2049, 129, 8).await;
    let missing = fixture.answer - 65;
    assert_eq!(fixture.advance().await.unwrap(), "preparing");
    let row = fixture
        .store
        .agent_log
        .find_one_and_delete(doc! {"agent_id":fixture.agent.id.as_str(),"seq":missing as i64})
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(
        fixture.advance().await,
        Err(SandboxStoreError::Corrupt(_) | SandboxStoreError::SequenceConflict)
    ));
    fixture.store.agent_log.insert_one(row).await.unwrap();

    fixture
        .replace(
            fixture.answer + 128,
            AgentLogKind::AgentMessage {
                content: "A later message".into(),
            },
        )
        .await;
    let mut refusal = Ok("preparing");
    for _ in 0..64 {
        match fixture.advance().await {
            Ok("preparing") => (),
            other => {
                refusal = other;
                break;
            }
        }
    }
    assert_eq!(refusal, Err(SandboxStoreError::NotFound));
    assert!(fixture
        .store
        .agent_log_prepared_answer(&fixture.agent, fixture.answer)
        .await
        .unwrap()
        .is_none());
    fixture
        .replace(
            fixture.answer + 128,
            AgentLogKind::ModeChanged {
                mode: "code".into(),
            },
        )
        .await;
    fixture.prepare().await;
    let terminal_sequence = fixture.agent.conversation.last_seq;
    fixture
        .replace(
            terminal_sequence,
            AgentLogKind::TurnCompleted {
                turn_sequence: START + 1,
            },
        )
        .await;
    assert!(matches!(
        fixture
            .store
            .agent_log_prepared_answer(&fixture.agent, fixture.answer)
            .await,
        Err(SandboxStoreError::Corrupt(_))
    ));
    fixture
        .replace(
            terminal_sequence,
            AgentLogKind::TurnCompleted {
                turn_sequence: START,
            },
        )
        .await;
    let db = fixture.client.database(&fixture.name);
    let deletions = MongoAccountDeletionStore::from_database(&db);
    deletions
        .request(&fixture.agent.owner, "erase-fixture", NOW)
        .await
        .unwrap();
    assert_eq!(
        fixture.advance().await,
        Err(SandboxStoreError::AccountDeletionInProgress)
    );
    assert!(matches!(
        fixture
            .store
            .agent_log_prepared_answer(&fixture.agent, fixture.answer)
            .await,
        Err(SandboxStoreError::AccountDeletionInProgress)
    ));
    fixture.cleanup().await;
}

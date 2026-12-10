use super::*;
use layer2_core::sandbox::{AgentMessageAssembly, AgentUpdateRecorder, DurableAgentUpdateRecorder};
use layer3_adapter::{ContentBlock, ContentChunk, ConversationUpdate, SessionUpdate};

async fn failpoint_fixture() -> (Client, Client, String, String) {
    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap();
    let suffix = uuid::Uuid::new_v4().simple().to_string();
    let name = format!("cma_queued_cancellation_{suffix}");
    let app = format!("cma-queued-cancellation-{suffix}");
    let admin = Client::with_uri_str(&uri).await.unwrap();
    let mut options = ClientOptions::parse(&uri).await.unwrap();
    options.app_name = Some(app.clone());
    (admin, Client::with_options(options).unwrap(), name, app)
}

async fn disable(admin: &Client) {
    admin
        .database("admin")
        .run_command(doc! {"configureFailPoint":"failCommand", "mode":"off"})
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a failpoint-enabled replica set"]
async fn queued_cancellation_retries_two_streaming_write_conflicts_back_to_back() {
    let (admin, client, name, app) = failpoint_fixture().await;
    let (stream, agent, parent) = fixture(&name, &admin).await;
    stream
        .reserve_command(live_request(&agent, &parent, "active-turn"))
        .await
        .unwrap();
    let claimed = stream
        .claim_next_command(claim_request(&agent, "worker", &layer2_core::now_rfc3339()))
        .await
        .unwrap()
        .unwrap();
    let claim = &claimed.work.lease.as_ref().unwrap().claim;
    stream
        .commit_agent_conversation(message_mutation(&agent, &parent, claim))
        .await
        .unwrap();
    let agent = stream.get_agent(&agent.id).await.unwrap().unwrap();
    let active_turn = agent.conversation.active_turn.unwrap();
    let runtime_generation = agent.conversation.runtime_generation.unwrap();
    let mut requests = Vec::new();
    for (source_key, cancellation_key) in [("first", "cancel-first"), ("second", "cancel-second")] {
        let source = record(
            stream
                .reserve_command(live_request(&agent, &parent, source_key))
                .await
                .unwrap(),
        );
        requests.push(cancellation(&agent, &parent, &source, cancellation_key));
    }
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let recorder = DurableAgentUpdateRecorder::with_incremental_output_policy(
        std::sync::Arc::new(stream.clone()),
        std::sync::Arc::default(),
        None,
        false,
        false,
        None,
        true,
    );
    let mut assembly = AgentMessageAssembly::default();
    let mut previous_revision = agent.revision;
    for request in requests {
        let configured = admin.database("admin").run_command(doc! {
            "configureFailPoint": "failCommand", "mode": {"times": 1_i32},
            "data": {"failCommands": ["update"], "appName": &app, "blockConnection": true,
                "blockTimeMS": 2000_i32, "errorCode": 112_i32,
                "errorLabels": ["TransientTransactionError"]},
        }).await.unwrap();
        let count = configured.get_i64("count")
            .or_else(|_| configured.get_i32("count").map(i64::from))
            .unwrap();
        let command_id = request.target.source_command_id.clone();
        let (cancelled, streamed) = tokio::join!(
            store.cancel_queued_response(request),
            async {
                admin.database("admin").run_command(doc! {
                    "waitForFailPoint": "failCommand", "timesEntered": count + 1, "maxTimeMS": 5000_i32,
                }).await.unwrap();
                for _ in 0..32 {
                    let result = recorder
                        .record_update(
                            &agent.id,
                            runtime_generation,
                            &mut assembly,
                            &ConversationUpdate::Said(SessionUpdate::AgentMessageChunk(
                                ContentChunk::new(ContentBlock::from("streamed text ")),
                            )),
                            layer2_core::now_rfc3339(),
                        )
                        .await
                        .unwrap();
                    assert!(result.appended.iter().any(|entry| matches!(
                        &entry.kind,
                        AgentLogKind::AgentMessageDelta { content, .. } if content == "streamed text "
                    )));
                }
                stream.get_agent(&agent.id).await.unwrap().unwrap()
            }
        );
        disable(&admin).await;
        assert_eq!(streamed.revision, previous_revision + 32);
        previous_revision = streamed.revision;
        let result = applied(cancelled.unwrap());
        assert_eq!(result.response.status, AgentResponseStatus::Cancelled);
        assert_eq!(result.response.receipt.envelope.command_id, command_id);
        assert_eq!(result.record.receipt.event_cursor, streamed.conversation.last_seq);
    }
    assert_eq!(
        stream.get_agent(&agent.id).await.unwrap().unwrap().conversation.active_turn,
        Some(active_turn)
    );
    admin.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a failpoint-enabled replica set"]
async fn queued_cancellation_commits_while_old_dispatch_transaction_is_paused() {
    let (admin, client, name, app) = failpoint_fixture().await;
    let (store, agent, parent, mut request, _) = queued(&name, &admin).await;
    let worker = MongoSandboxStore::open(&client, &name).await.unwrap();
    let claimed = store
        .claim_next_command(claim_request(
            &agent,
            "old-dispatch",
            &layer2_core::now_rfc3339(),
        ))
        .await
        .unwrap()
        .unwrap();
    let claim = claimed.work.lease.as_ref().unwrap().claim.clone();
    request.target.expected_command_revision = claimed.revision;
    let mutation = message_mutation(&agent, &parent, &claim);
    let configured = admin.database("admin").run_command(doc! {
        "configureFailPoint":"failCommand", "mode":{"times":1_i32},
        "data":{"failCommands":["update"], "appName":&app, "blockConnection":true, "blockTimeMS":5000_i32},
    }).await.unwrap();
    let count = configured
        .get_i64("count")
        .or_else(|_| configured.get_i32("count").map(i64::from))
        .unwrap();
    let dispatch = tokio::spawn(async move { worker.commit_agent_conversation(mutation).await });
    let reached = admin
        .database("admin")
        .run_command(
            doc! {"waitForFailPoint":"failCommand", "timesEntered":count+1, "maxTimeMS":5000_i32},
        )
        .await;
    let cancelled = store.cancel_queued_response(request).await;
    disable(&admin).await;
    let dispatch = dispatch.await.unwrap();
    reached.unwrap();
    assert!(dispatch.is_err());
    assert_eq!(
        applied(cancelled.unwrap()).response.status,
        AgentResponseStatus::Cancelled
    );
    assert_eq!(store.get_agent(&agent.id).await.unwrap(), Some(agent));
    assert_eq!(
        store
            .agent_commands
            .count_documents(doc! {"record.work.dispatch":{"$ne":mongodb::bson::Bson::Null}})
            .await
            .unwrap(),
        0
    );
    admin.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a failpoint-enabled replica set"]
async fn queued_cancellation_unknown_commit_recovers_one_receipt_and_one_effect() {
    let (admin, client, name, app) = failpoint_fixture().await;
    let (store, _, _, request, _) = queued(&name, &client).await;
    admin.database("admin").run_command(doc! {
        "configureFailPoint":"failCommand", "mode":{"times":5_i32},
        "data":{"failCommands":["commitTransaction"], "appName":&app,
            "writeConcernError":{"code":50_i32,"codeName":"MaxTimeMSExpired","errmsg":"injected queued cancellation ambiguity"}},
    }).await.unwrap();
    let result = store.cancel_queued_response(request.clone()).await;
    disable(&admin).await;
    assert_eq!(result.unwrap_err(), CommandLedgerError::Unavailable);
    crate::store::test_visibility::majority_barrier(&admin, &name).await;
    let original = applied(store.cancel_queued_response(request.clone()).await.unwrap());
    let second = MongoSandboxStore::open(&admin, &name).await.unwrap();
    assert_eq!(
        applied(second.cancel_queued_response(request).await.unwrap()),
        original
    );
    assert_eq!(original.response.status, AgentResponseStatus::Cancelled);
    assert_eq!(
        store.agent_commands.count_documents(doc! {}).await.unwrap(),
        2
    );
    assert_eq!(
        store
            .command_authorization_audits
            .count_documents(doc! {})
            .await
            .unwrap(),
        1
    );
    admin.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a failpoint-enabled replica set"]
async fn queued_cancellation_committed_absence_excludes_the_paused_old_intent() {
    let (admin, client, name, app) = failpoint_fixture().await;
    let (store, agent, _, request, _) = queued(&name, &admin).await;
    let old_store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let old_request = request.clone();
    let configured = admin.database("admin").run_command(doc! {
        "configureFailPoint":"failCommand", "mode":{"times":1_i32},
        "data":{"failCommands":["update"], "appName":&app, "blockConnection":true, "blockTimeMS":5000_i32},
    }).await.unwrap();
    let count = configured
        .get_i64("count")
        .or_else(|_| configured.get_i32("count").map(i64::from))
        .unwrap();
    let old = tokio::spawn(async move { old_store.cancel_queued_response(old_request).await });
    let reached = admin
        .database("admin")
        .run_command(
            doc! {"waitForFailPoint":"failCommand", "timesEntered":count+1, "maxTimeMS":5000_i32},
        )
        .await;
    let claimed = store
        .claim_next_command(claim_request(
            &agent,
            "new-worker",
            &layer2_core::now_rfc3339(),
        ))
        .await;
    let proof = store.cancel_queued_response(request.clone()).await;
    disable(&admin).await;
    let old = old.await.unwrap();
    reached.unwrap();
    let claimed = claimed.unwrap().unwrap();
    assert!(claimed.revision > request.target.expected_command_revision);
    assert_eq!(proof.unwrap(), QueuedCancellationOutcome::NotAdmitted);
    assert_eq!(old.unwrap(), QueuedCancellationOutcome::NotAdmitted);
    assert_eq!(
        store
            .get_command(&claimed.receipt.envelope.command_id)
            .await
            .unwrap(),
        Some(claimed)
    );
    assert_eq!(
        store.agent_commands.count_documents(doc! {}).await.unwrap(),
        1
    );
    assert_eq!(
        store
            .command_authorization_audits
            .count_documents(doc! {})
            .await
            .unwrap(),
        0
    );
    assert_eq!(store.get_agent(&agent.id).await.unwrap(), Some(agent));
    admin.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a failpoint-enabled replica set"]
async fn queued_cancellation_unknown_absence_commit_does_not_expose_a_proof() {
    let (admin, client, name, app) = failpoint_fixture().await;
    let (store, agent, _, request, _) = queued(&name, &client).await;
    store
        .claim_next_command(claim_request(
            &agent,
            "new-worker",
            &layer2_core::now_rfc3339(),
        ))
        .await
        .unwrap()
        .unwrap();
    admin.database("admin").run_command(doc! {
        "configureFailPoint":"failCommand", "mode":{"times":5_i32},
        "data":{"failCommands":["commitTransaction"], "appName":&app,
            "writeConcernError":{"code":50_i32,"codeName":"MaxTimeMSExpired","errmsg":"injected queued cancellation proof ambiguity"}},
    }).await.unwrap();
    let result = store.cancel_queued_response(request.clone()).await;
    disable(&admin).await;
    assert_eq!(result.unwrap_err(), CommandLedgerError::Unavailable);
    assert_eq!(
        store.cancel_queued_response(request).await.unwrap(),
        QueuedCancellationOutcome::NotAdmitted
    );
    assert_eq!(
        store.agent_commands.count_documents(doc! {}).await.unwrap(),
        1
    );
    assert_eq!(
        store
            .command_authorization_audits
            .count_documents(doc! {})
            .await
            .unwrap(),
        0
    );
    admin.database(&name).drop().await.unwrap();
}

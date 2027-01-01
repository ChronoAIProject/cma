use super::*;
use crate::store::sandbox_mongo_integration_tests::capacity_fixtures::fill_normal_capacity;
use layer3_adapter::{ConversationUpdate, ConversationUsage};
use mongodb::{bson::Document, options::ClientOptions};

/// How the commit that closes the full turn loses its reply.
struct LostReply {
    app: String,
    /// The database has kept the commit.
    kept: bool,
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn capacity_refused_usage_settles_budget_and_public_response_exactly_once() {
    let (client, name) = database("capacity_usage_budget").await;
    Box::pin(settle_refused_usage(&client, &name, None)).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a failpoint-enabled replica set"]
async fn capacity_refused_usage_debits_only_a_kept_commit_without_its_reply() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap();
    for kept in [true, false] {
        let suffix = uuid::Uuid::new_v4().simple();
        let name = format!("cma_capacity_reply_{suffix}");
        let app = format!("capacity-reply-{suffix}");
        let mut options = ClientOptions::parse(&uri).await.unwrap();
        options.app_name = Some(app.clone());
        let client = Client::with_options(options).unwrap();
        let lost = Some(LostReply { app, kept });
        Box::pin(settle_refused_usage(&client, &name, lost)).await;
    }
}

/// Every row that holds an amount: the turn, the owner and the platform.
async fn budget_rows(store: &MongoSandboxStore) -> Vec<Document> {
    let rows = store.model_budget.find(doc! {}).sort(doc! {"_id": 1});
    rows.await.unwrap().try_collect().await.unwrap()
}

async fn settle_refused_usage(client: &Client, name: &str, lost: Option<LostReply>) {
    let (store, agent, parent, execution, authority, sends) = composed_with_history(
        client,
        name,
        Arc::new(FixedSandboxCredentialPrerequisite::Ready),
        active_sandbox("sbx_commands"),
        Some((100, true)),
    )
    .await;
    super::super::budget_tests::configure(&store, &agent.owner).await;
    let admitted = record(
        store
            .reserve_command(live_request(&agent, &parent, "usage-capacity"))
            .await
            .unwrap(),
    );
    let id = &admitted.receipt.envelope.command_id;
    let worker = AgentCommandWorker::new(store.clone(), execution, "usage-worker".into()).unwrap();
    worker.run_one(id).await.unwrap();
    let working = store.get_agent(&agent.id).await.unwrap().unwrap();
    let full = fill_normal_capacity(&store, working, false).await;
    let recorder = DurableAgentUpdateRecorder::new(store.clone());
    let update = ConversationUpdate::Usage(ConversationUsage {
        turn_id: "measured-capacity-turn".into(),
        input_tokens: 80,
        output_tokens: 12,
        last_input_tokens: 80,
        last_output_tokens: 12,
        context_used: 4000,
        context_window: Some(8000),
        counters_reset: false,
    });
    let reserved = budget_rows(&store).await;
    let admin = client.database("admin");
    // The server counts the faults since its start.
    let mut before = 0;
    if let Some(LostReply { app, kept }) = &lost {
        let mut data = doc! {"failCommands": ["commitTransaction"], "appName": app};
        if *kept {
            let error = doc! {"code": 50_i32, "codeName": "MaxTimeMSExpired", "errmsg": "injected"};
            data.insert("writeConcernError", error);
        } else {
            data.insert("errorCode", 50_i32);
            data.insert("errorLabels", ["UnknownTransactionCommitResult"]);
        }
        let fault =
            doc! {"configureFailPoint": "failCommand", "mode": {"times": 5_i32}, "data": data};
        before = faults(&admin.run_command(fault).await.unwrap());
    }
    let outcome = recorder
        .record_update(
            &agent.id,
            1,
            &mut AgentMessageAssembly::default(),
            &update,
            layer2_core::now_rfc3339(),
        )
        .await;
    if let Some(LostReply { kept, .. }) = &lost {
        let off = doc! {"configureFailPoint": "failCommand", "mode": "off"};
        let after = faults(&admin.run_command(off).await.unwrap());
        assert_eq!(after - before, 5, "every reply is lost");
        if !kept {
            assert!(outcome.is_err(), "{outcome:?}");
            assert_eq!(budget_rows(&store).await, reserved, "nothing is debited");
            client.database(name).drop().await.unwrap();
            return;
        }
    }
    assert!(outcome.unwrap().turn_closed);
    let saved = store.get_agent(&agent.id).await.unwrap().unwrap();
    let usage = saved.conversation.observations.usage.as_ref().unwrap();
    assert_eq!((usage.input_tokens, usage.output_tokens), (80, 12));
    assert_eq!(usage.context_used, 4000);
    let turn = full.conversation.active_turn.unwrap();
    let budget = store
        .model_budget
        .find_one(doc! {"_id":format!("turn:{}:{turn}",agent.id)})
        .await
        .unwrap()
        .unwrap();
    let reservation = budget
        .get_document("record")
        .unwrap()
        .get_document("reservation")
        .unwrap();
    assert!(reservation.get_bool("settled").unwrap());
    assert_eq!(reservation.get_i64("observed").unwrap(), 92);
    let settled = budget_rows(&store).await;
    assert_ne!(settled, reserved);
    worker.run_one(id).await.unwrap();
    let response = super::capacity_public::response(
        store.clone(),
        &agent,
        authority,
        admitted.receipt.response_id.as_ref().unwrap(),
    )
    .await;
    assert_eq!(response["status"], "failed");
    assert_eq!(response["error"]["code"], "agent_log_capacity_exceeded");
    assert_eq!(response["usage"]["input_tokens"], 80);
    assert_eq!(response["usage"]["output_tokens"], 12);
    assert!(recorder
        .record_update(
            &agent.id,
            1,
            &mut AgentMessageAssembly::default(),
            &update,
            layer2_core::now_rfc3339()
        )
        .await
        .is_err());
    assert_eq!(
        store
            .model_budget
            .find_one(doc! {"_id":budget.get_str("_id").unwrap()})
            .await
            .unwrap()
            .unwrap(),
        budget
    );
    assert_eq!(budget_rows(&store).await, settled, "one debit");
    assert_eq!(sends.load(Ordering::SeqCst), 1);
    let logs = store
        .agent_log(&agent.id, full.conversation.last_seq, 20)
        .await
        .unwrap();
    assert_eq!(
        logs.iter()
            .filter(|e| matches!(e.kind, AgentLogKind::UsageUpdated { .. }))
            .count(),
        1
    );
    assert_eq!(
        logs.iter()
            .filter(|e| matches!(e.kind, AgentLogKind::TurnFailed { .. }))
            .count(),
        1
    );
    client.database(name).drop().await.unwrap();
}

fn faults(reply: &Document) -> i64 {
    let small = |_| reply.get_i32("count").map(i64::from);
    reply.get_i64("count").or_else(small).unwrap()
}

use super::*;
use crate::store::agent_commands::reconcile_park::FIELD;
use crate::store::command_reconciliation_recovery;
use crate::store::sandbox_mongo::start_transaction;
use crate::store::sandbox_mongo_integration_tests::command_ledger_tests::work_tests::with_legacy_command_rows;
use crate::store::transaction_terminal::GuardedTerminal as _;
use cma_conversation_service::agent_command_worker::AgentCommandWorker;

#[path = "reconcile_readback_tests.rs"]
mod readback;

async fn finish(store: &MongoSandboxStore, agent: &Agent) {
    // A durable runtime loss supplies a terminal outcome for the old dispatch.
    let mut changed = store.get_agent(&agent.id).await.unwrap().unwrap();
    let revision = changed.revision;
    changed.conversation.runtime_generation = Some(99);
    changed.revision += 1;
    store.save_agent(revision, changed).await.unwrap();
}

async fn invalid_lane(store: &MongoSandboxStore, agent: &Agent) -> Document {
    let filter = doc! {"_id": agent.id.as_str()};
    let original = store
        .agent_command_orders
        .find_one(filter.clone())
        .await
        .unwrap()
        .unwrap();
    store
        .agent_command_orders
        .update_one(filter, doc! {"$set": {"last_order": -1_i64}})
        .await
        .unwrap();
    original
}

async fn restore_lane(store: &MongoSandboxStore, agent: &Agent, original: Document) {
    store
        .agent_command_orders
        .replace_one(doc! {"_id": agent.id.as_str()}, original)
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn park_survives_restart_and_exact_repair_preserves_dispatch() {
    let (client, name) = database("reconcile_park_repair").await;
    let (store, agent, command, _) = working(&client, &name, 40, false).await;
    let id = &command.receipt.envelope.command_id;
    let original_lane = invalid_lane(&store, &agent).await;
    let second = MongoSandboxStore::open(&client, &name).await.unwrap();
    let (one, two) = tokio::join!(store.reconcile_command(id), second.reconcile_command(id));
    assert_eq!(one.unwrap(), command);
    assert_eq!(two.unwrap(), command);
    let restarted = MongoSandboxStore::open(&client, &name).await.unwrap();
    let page = PageRequest::new(1, None).unwrap();
    assert!(restarted
        .command_work_page(&page)
        .await
        .unwrap()
        .items
        .is_empty());
    // The legacy public record reader and status-based scan can still read it.
    let raw = restarted
        .agent_commands
        .find_one(doc! {"_id":id.as_str(),"status":"in_progress"})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        crate::store::agent_commands::records::read(&raw).unwrap(),
        command
    );
    assert_eq!(
        restarted
            .agent_command_orders
            .find_one(doc! {"_id":agent.id.as_str()})
            .await
            .unwrap()
            .unwrap()
            .get_i64("command_reconciliation_fence")
            .ok(),
        Some(1)
    );

    let db = client.database(&name);
    let show = || command_reconciliation_recovery::run(&client, &db, id.as_str(), None);
    let receipt = show().await.unwrap();
    assert_eq!(receipt["reason"], "invalid_lane");
    let stale = receipt["retry_token"].as_str().unwrap();
    restore_lane(&store, &agent, original_lane).await;
    finish(&store, &agent).await;
    let retry =
        |token| command_reconciliation_recovery::run(&client, &db, id.as_str(), Some(token));
    assert_eq!(retry(stale).await.unwrap()["requeued"], false);
    assert_eq!(restarted.reconcile_command(id).await.unwrap(), command);
    let receipt = show().await.unwrap();
    assert_eq!(
        retry(receipt["retry_token"].as_str().unwrap())
            .await
            .unwrap()["requeued"],
        true
    );
    let settled = restarted.reconcile_command(id).await.unwrap();
    assert_eq!(settled.status, AgentResponseStatus::Failed);
    assert_eq!(settled.work.dispatch, command.work.dispatch);
    assert_eq!(settled.revision, command.revision + 1);
    assert_eq!(store.reconcile_command(id).await.unwrap(), settled);
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn stale_invalid_lane_snapshot_cannot_park_a_settled_command() {
    let (client, name) = database("reconcile_park_race").await;
    let (store, agent, command, _) = working(&client, &name, 40, false).await;
    let id = &command.receipt.envelope.command_id;
    let lane = invalid_lane(&store, &agent).await;
    let mut session = client.start_session().await.unwrap();
    start_transaction(&mut session).await.unwrap();
    store
        .agent_command_orders
        .find_one(doc! {"_id":agent.id.as_str()})
        .session(&mut session)
        .await
        .unwrap()
        .unwrap();

    let second = MongoSandboxStore::open(&client, &name).await.unwrap();
    restore_lane(&second, &agent, lane).await;
    publish_terminal(&store, &agent, &command).await;
    let settled = second.reconcile_command(id).await.unwrap();
    assert!(settled.status.is_terminal());
    assert!(
        crate::store::agent_commands::reconcile::apply(&store, id, &mut session)
            .await
            .is_err()
    );
    session.abort_guarded().await.unwrap();
    assert_eq!(store.get_command(id).await.unwrap().unwrap(), settled);
    assert!(!store
        .agent_commands
        .find_one(doc! {"_id": id.as_str()})
        .await
        .unwrap()
        .unwrap()
        .contains_key(FIELD));
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn unsupported_command_stays_byte_identical_and_discovery_advances() {
    let (client, name) = database("reconcile_bad_page").await;
    let (store, _, command, execution) = working(&client, &name, 40, false).await;
    let worker = AgentCommandWorker::new(store.clone(), execution, "page".into()).unwrap();
    let poison = "000-unreadable";
    store
        .agent_commands
        .insert_one(doc! {
            "_id": poison, "status": "in_progress",
            "document_schema_version": 9999_i64, "record": "unsupported",
            FIELD: {"version": 7_i32, "future_field": [1_i32, 2_i64]},
        })
        .await
        .unwrap();
    let raw_commands = store
        .agent_commands
        .clone_with_type::<mongodb::bson::RawDocumentBuf>();
    let filter = doc! {"_id": poison};
    let before = raw_commands
        .find_one(filter.clone())
        .await
        .unwrap()
        .unwrap();
    let first = worker
        .discover(&PageRequest::new(1, None).unwrap())
        .await
        .unwrap();
    assert!(first.items.is_empty());
    assert_eq!(first.next.as_deref(), Some(poison));
    let next = worker
        .discover(&PageRequest::new(1, first.next).unwrap())
        .await
        .unwrap();
    assert_eq!(next.items, vec![command.clone()]);
    let repeated = store
        .command_work_page(&PageRequest::new(1, None).unwrap())
        .await
        .unwrap();
    assert!(repeated.items.is_empty());
    assert_eq!(repeated.next.as_deref(), Some(poison));
    let healthy = store
        .command_work_page(&PageRequest::new(1, repeated.next).unwrap())
        .await
        .unwrap();
    assert_eq!(healthy.items, vec![command]);
    let after = raw_commands.find_one(filter).await.unwrap().unwrap();
    assert_eq!(before.as_bytes(), after.as_bytes());
    client.database(&name).drop().await.unwrap();
}

async fn fault_client() -> (Client, String, String) {
    let mut options =
        ClientOptions::parse(std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap())
            .await
            .unwrap();
    let app = format!("reconcile-park-{}", uuid::Uuid::new_v4().simple());
    options.app_name = Some(app.clone());
    let client = Client::with_options(options).unwrap();
    let name = format!("cma_reconcile_park_{}", uuid::Uuid::new_v4().simple());
    (client, app, name)
}

#[tokio::test]
#[ignore = "requires failCommand on a disposable MongoDB replica set"]
async fn transient_find_retries_and_settles_once() {
    let (client, app, name) = fault_client().await;
    let (store, agent, command, _) = working(&client, &name, 40, false).await;
    let id = &command.receipt.envelope.command_id;
    with_legacy_command_rows(&store, id, publish_terminal(&store, &agent, &command)).await;
    let admin = client.database("admin");
    let off = || admin.run_command(doc! {"configureFailPoint":"failCommand","mode":"off"});
    admin
        .run_command(doc! {
            "configureFailPoint":"failCommand", "mode":{"times":1},
            "data":{"failCommands":["find"],"appName":&app,"errorCode":50},
        })
        .await
        .unwrap();
    let outcome = store.reconcile_command(id).await;
    off().await.unwrap();
    assert_eq!(outcome, Err(CommandLedgerError::Unavailable));
    assert_eq!(store.get_command(id).await.unwrap().unwrap(), command);
    let settled = store.reconcile_command(id).await.unwrap();
    assert_eq!(settled.status, AgentResponseStatus::Completed);
    assert_eq!(settled.revision, command.revision + 1);
    assert_eq!(settled.work.dispatch, command.work.dispatch);
    assert_eq!(store.reconcile_command(id).await.unwrap(), settled);
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires failCommand on a disposable MongoDB replica set"]
async fn unknown_park_commit_resolves() {
    let (client, app, name) = fault_client().await;
    let (store, agent, command, _) = working(&client, &name, 40, false).await;
    let id = &command.receipt.envelope.command_id;
    invalid_lane(&store, &agent).await;
    let admin = client.database("admin");
    admin
        .run_command(doc! {
            "configureFailPoint":"failCommand", "mode":{"times":5},
            "data":{"failCommands":["commitTransaction"],"appName":&app,
                "writeConcernError":{"code":50,"codeName":"MaxTimeMSExpired","errmsg":"test"}},
        })
        .await
        .unwrap();
    let outcome = store.reconcile_command(id).await;
    admin
        .run_command(doc! {"configureFailPoint":"failCommand","mode":"off"})
        .await
        .unwrap();
    assert_eq!(outcome.unwrap(), command);
    let raw = store
        .agent_commands
        .find_one(doc! {"_id":id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        raw.get_document(FIELD).unwrap().get_bool("parked").ok(),
        Some(true)
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn legacy_replaced_dispatch_event_parks_without_settling_or_reissuing() {
    let (client, name) = database("reconcile_legacy_fence").await;
    let (store, agent, command, _) = working(&client, &name, 40, false).await;
    let dispatch = command.work.dispatch.as_ref().unwrap();
    let id = &command.receipt.envelope.command_id;
    assert_eq!(
        store.get_command_for_read(id).await.unwrap(),
        Some((command.clone(), false))
    );
    assert!(store.response_source_matches(&command).await.unwrap());
    let filter = doc! {"agent_id":agent.id.as_str(), "seq":dispatch.operation_sequence as i64};
    let raw = store
        .agent_log
        .find_one(filter.clone())
        .await
        .unwrap()
        .unwrap();
    let mut entry = crate::store::agent_log::read_entry(&raw).unwrap();
    entry.kind = AgentLogKind::ModeChanged {
        mode: "replacement".into(),
    };
    let replacement = crate::store::agent_log::log_document(&entry).unwrap();
    store
        .agent_log
        .replace_one(filter.clone(), replacement.clone())
        .await
        .unwrap();
    assert_eq!(store.reconcile_command(id).await.unwrap(), command);
    assert_eq!(store.reconcile_command(id).await.unwrap(), command);
    let row = store
        .agent_commands
        .find_one(doc! {"_id":id.as_str()})
        .await
        .unwrap()
        .unwrap();
    let block = row.get_document(FIELD).unwrap();
    assert_eq!(block.get_str("reason").unwrap(), "invalid_evidence");
    assert!(block.get_bool("parked").unwrap());
    let budget: Vec<Document> = store
        .model_budget
        .find(doc! {})
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap();
    for _ in 0..2 {
        assert_eq!(
            store.get_command_for_read(id).await.unwrap(),
            Some((command.clone(), true))
        );
        assert!(!store.response_source_matches(&command).await.unwrap());
    }
    assert_eq!(
        store
            .agent_commands
            .find_one(doc! {"_id": id.as_str()})
            .await
            .unwrap(),
        Some(row)
    );
    let after_budget: Vec<Document> = store
        .model_budget
        .find(doc! {})
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap();
    assert_eq!(after_budget, budget);
    assert_eq!(
        store.agent_log.find_one(filter.clone()).await.unwrap(),
        Some(replacement)
    );
    let db = client.database(&name);
    let receipt = command_reconciliation_recovery::run(&client, &db, id.as_str(), None)
        .await
        .unwrap();
    let token = receipt["retry_token"].as_str().unwrap();
    assert_eq!(
        command_reconciliation_recovery::run(&client, &db, id.as_str(), Some(token))
            .await
            .unwrap()["requeued"],
        true
    );
    assert_eq!(
        store.get_command_for_read(id).await.unwrap(),
        Some((command.clone(), false))
    );
    assert!(!store.response_source_matches(&command).await.unwrap());
    store.agent_log.replace_one(filter, raw).await.unwrap();
    assert!(store.response_source_matches(&command).await.unwrap());
    store
        .agent_log
        .delete_one(doc! {"agent_id": agent.id.as_str(), "seq": dispatch.turn_sequence as i64})
        .await
        .unwrap();
    assert!(!store.response_source_matches(&command).await.unwrap());
    client.database(&name).drop().await.unwrap();
}

#[path = "reconcile_closed_approval_tests.rs"]
mod closed_approval;

#[path = "reconcile_legacy_fence_tests.rs"]
mod legacy_fence;

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn missing_interior_legacy_suffix_defers_until_restored() {
    use crate::store::agent_log_integrity::trusted_summary_at_head;
    let (client, name) = database("reconcile_suffix_gap").await;
    let (store, agent, command, execution) = working(&client, &name, 40, true).await;
    let agent = store.get_agent(&agent.id).await.unwrap().unwrap();
    let id = &command.receipt.envelope.command_id;
    let dispatch = command.work.dispatch.as_ref().unwrap();
    assert!(store.bounded_log_enabled(&agent.id));
    assert!(dispatch.turn_sequence < agent.conversation.last_seq);
    assert!(agent.conversation.last_seq - dispatch.operation_sequence < 16);
    let event_filter = doc! {"agent_id":agent.id.as_str(), "seq":dispatch.turn_sequence as i64};
    let missing = store
        .agent_log
        .find_one(event_filter.clone())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        store
            .agent_log
            .delete_one(event_filter)
            .await
            .unwrap()
            .deleted_count,
        1
    );

    let agent_row = store
        .agents
        .find_one(doc! {"_id":agent.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    let mut session = client.start_session().await.unwrap();
    start_transaction(&mut session).await.unwrap();
    assert!(
        trusted_summary_at_head(&store, &agent, &agent_row, &mut session)
            .await
            .unwrap()
            .is_some()
    );
    session.abort_guarded().await.unwrap();

    assert_eq!(store.reconcile_command(id).await.unwrap(), command);
    let filter = doc! {"_id":id.as_str()};
    let row = store
        .agent_commands
        .find_one(filter.clone())
        .await
        .unwrap()
        .unwrap();
    let disposition = row.get_document(FIELD).unwrap();
    assert_eq!(disposition.get_str("reason").unwrap(), "missing_evidence");
    assert!(!disposition.get_bool("parked").unwrap());
    let worker = AgentCommandWorker::new(store.clone(), execution, "suffix-gap".into()).unwrap();
    let page = PageRequest::new(1, None).unwrap();
    assert!(worker.discover(&page).await.unwrap().items.is_empty());

    store.agent_log.insert_one(missing).await.unwrap();
    store
        .agent_commands
        .update_one(
            filter,
            doc! {"$set":{
                format!("{FIELD}.retry_after"): mongodb::bson::DateTime::from_millis(0)
            }},
        )
        .await
        .unwrap();
    assert_eq!(
        worker.discover(&page).await.unwrap().items,
        vec![command.clone()]
    );
    publish_terminal(&store, &agent, &command).await;
    let settled = store.reconcile_command(id).await.unwrap();
    assert_eq!(settled.status, AgentResponseStatus::Completed);
    assert_eq!(settled.work.dispatch, command.work.dispatch);
    client.database(&name).drop().await.unwrap();
}

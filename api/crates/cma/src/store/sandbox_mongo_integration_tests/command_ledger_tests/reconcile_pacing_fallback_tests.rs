use super::*;
use crate::runtime_request_audit::tests::LogCapture;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn malformed_or_absent_agent_heads_record_bounded_deferral() {
    use cma_core_store::agent_commands::command_review::RECONCILIATION_MARKER as FIELD;
    let (client, name) = database("reconcile_invalid_head").await;
    let (store, agent, command, execution) = working(&client, &name, 1_000, false).await;
    let original = store
        .agents
        .find_one(doc! {"_id": agent.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    let worker = AgentCommandWorker::with_recheck_delay(
        store.clone(),
        execution,
        "fallback".into(),
        Duration::from_secs(1),
    )
    .unwrap();
    let id = &command.receipt.envelope.command_id;
    for (mutation, reason) in [
        (
            doc! { "$unset": { "record.conversation.last_seq": "" } },
            "agent_read",
        ),
        (
            doc! { "$set": { "record.conversation.last_seq": "invalid" } },
            "agent_read",
        ),
        (
            doc! { "$set": { "record.conversation.runtime_generation": -1_i64 } },
            "agent_read",
        ),
        (
            doc! { "$set": { "record.conversation.active_turn": "invalid" } },
            "agent_read",
        ),
        (
            doc! { "$set": { "document_schema_version": 9_999_i64 } },
            "unsupported_agent",
        ),
    ] {
        store
            .agents
            .update_one(doc! {"_id": agent.id.as_str()}, mutation)
            .await
            .unwrap();
        assert!(store
            .command_reconcile_heads(std::slice::from_ref(&agent.id))
            .await
            .unwrap()
            .is_empty());
        let discovery = worker
            .discover_scheduled(&PageRequest::new(50, None).unwrap())
            .await
            .unwrap();
        assert_eq!(discovery.page.items.len(), 1);
        assert!(!discovery.page.items[0].reconcile_current);
        worker.run_scheduled(id).await.unwrap();
        assert_eq!(store.get_command(id).await.unwrap().unwrap(), command);
        let row = store
            .agent_commands
            .find_one(doc! {"_id": id.as_str()})
            .await
            .unwrap()
            .unwrap();
        let marker = row.get_document(FIELD).unwrap();
        assert_eq!(marker.get_str("reason").ok(), Some(reason));
        assert_eq!(marker.get_bool("parked").ok(), Some(false));
        assert!(worker
            .discover(&PageRequest::default())
            .await
            .unwrap()
            .items
            .is_empty());
        store
            .agents
            .replace_one(doc! {"_id": agent.id.as_str()}, original.clone())
            .await
            .unwrap();
        store.agent_commands.update_one(
            doc! {"_id": id.as_str()},
            doc! {"$set": {format!("{FIELD}.retry_after"): mongodb::bson::DateTime::from_millis(0)}},
        ).await.unwrap();
    }
    store
        .agents
        .delete_one(doc! {"_id": agent.id.as_str()})
        .await
        .unwrap();
    assert!(store
        .command_reconcile_heads(std::slice::from_ref(&agent.id))
        .await
        .unwrap()
        .is_empty());
    let discovery = worker
        .discover_scheduled(&PageRequest::new(50, None).unwrap())
        .await
        .unwrap();
    assert!(!discovery.page.items[0].reconcile_current);
    worker.run_scheduled(id).await.unwrap();
    let row = store
        .agent_commands
        .find_one(doc! {"_id": id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        row.get_document(FIELD).unwrap().get_str("reason").ok(),
        Some("missing_agent")
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn stopped_and_replaced_runtimes_still_settle_lost_with_both_admission_modes() {
    for bounded in [false, true] {
        for replaced in [false, true] {
            let (client, name) = database("reconcile_runtime_lost").await;
            let (store, agent, command, execution) = working(&client, &name, 1_000, bounded).await;
            let mut changed = store.get_agent(&agent.id).await.unwrap().unwrap();
            let revision = changed.revision;
            if replaced {
                changed.conversation.runtime_generation = Some(99);
            } else {
                changed.status = AgentStatus::Stopped;
            }
            // Use the revision-checked writer so a generation change invalidates
            // the old trusted checkpoint instead of corrupting its bound revision.
            changed.revision += 1;
            store.save_agent(revision, changed).await.unwrap();
            let worker = AgentCommandWorker::with_recheck_delay(
                store.clone(),
                execution,
                "lost".into(),
                Duration::from_secs(1),
            )
            .unwrap();
            let discovery = worker
                .discover_scheduled(&PageRequest::new(50, None).unwrap())
                .await
                .unwrap();
            assert!(!discovery.page.items[0].reconcile_current);
            assert_eq!(
                worker
                    .run_scheduled(&command.receipt.envelope.command_id)
                    .await
                    .unwrap(),
                Duration::ZERO
            );
            let settled = store
                .get_command(&command.receipt.envelope.command_id)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(settled.status, AgentResponseStatus::Failed);
            assert_eq!(
                settled.work.failure.unwrap().code,
                CommandFailureCode::RuntimeLost
            );
            client.database(&name).drop().await.unwrap();
        }
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn mongo_heads_timeout_returns_unavailable_and_does_not_change_the_command() {
    let mut options =
        ClientOptions::parse(std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap())
            .await
            .unwrap();
    let app = format!("reconcile-heads-{}", uuid::Uuid::new_v4().simple());
    options.app_name = Some(app.clone());
    let client = Client::with_options(options).unwrap();
    let name = format!("cma_reconcile_timeout_{}", uuid::Uuid::new_v4().simple());
    let (store, agent, command, _) = working(&client, &name, 1_000, false).await;
    client
        .database("admin")
        .run_command(doc! {
            "configureFailPoint": "failCommand", "mode": {"times": 1_i32},
            "data": {"failCommands": ["find"], "appName": app, "errorCode": 50_i32}
        })
        .await
        .unwrap();
    let result = store
        .command_reconcile_heads(std::slice::from_ref(&agent.id))
        .await;
    client
        .database("admin")
        .run_command(doc! {"configureFailPoint":"failCommand", "mode":"off"})
        .await
        .unwrap();
    assert_eq!(result, Err(CommandLedgerError::Unavailable));
    assert_eq!(
        store
            .reconcile_command(&command.receipt.envelope.command_id)
            .await
            .unwrap(),
        command
    );
    client.database(&name).drop().await.unwrap();
}

async fn budget_rows(store: &MongoSandboxStore) -> Vec<Document> {
    store
        .model_budget
        .find(doc! {})
        .sort(doc! {"_id": 1})
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap()
}

fn assert_no_reconciliation_retry(log: &LogCapture) {
    let log = log.text();
    assert!(!log.contains("Agent command work failed"), "{log}");
    assert!(
        !log.contains("Dispatched command reconciliation failed; scheduling retry"),
        "{log}"
    );
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn absent_agent_defers_dispatched_work_across_polls_and_restart() {
    use cma_core_store::agent_commands::command_review::RECONCILIATION_MARKER as FIELD;

    let (client, name) = database("reconcile_absent_restart").await;
    let (store, agent, command, execution) = working(&client, &name, 40, false).await;
    let worker = reconcile_worker(store.clone(), execution.clone(), "before-restart");
    let page = PageRequest::default();
    let id = &command.receipt.envelope.command_id;
    assert_eq!(
        worker.discover(&page).await.unwrap().items,
        vec![command.clone()]
    );
    assert_eq!(
        store
            .agents
            .delete_one(doc! {"_id": agent.id.as_str()})
            .await
            .unwrap()
            .deleted_count,
        1
    );

    let (log, _subscriber) = capture_reconciliation_log();
    assert_scheduled(worker.clone(), Some((id, RECHECK_DELAY))).await;
    let filter = doc! {"_id": id.as_str()};
    let row = store
        .agent_commands
        .find_one(filter.clone())
        .await
        .unwrap()
        .unwrap();
    let marker = row.get_document(FIELD).unwrap();
    assert_eq!(marker.get_str("reason").unwrap(), "missing_agent");
    assert!(!marker.get_bool("parked").unwrap());
    assert_eq!(
        marker
            .get_datetime("retry_after")
            .unwrap()
            .timestamp_millis()
            - marker.get_datetime("first_at").unwrap().timestamp_millis(),
        60_000
    );
    for _ in 0..3 {
        assert_scheduled(worker.clone(), None).await;
    }
    drop(worker);
    let reopened = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
    let worker = reconcile_worker(reopened.clone(), execution, "after-restart");
    assert_scheduled(worker.clone(), None).await;
    assert_eq!(worker.run_scheduled(id).await, Ok(RECHECK_DELAY));
    assert_eq!(
        reopened.agent_commands.find_one(filter).await.unwrap(),
        Some(row)
    );
    assert_eq!(reopened.get_command(id).await.unwrap(), Some(command));
    assert_eq!(
        log.text()
            .matches("event=\"agent_command_reconciliation_blocked\"")
            .count(),
        1
    );
    assert_no_reconciliation_retry(&log);
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn vanished_command_drops_only_the_stale_candidate() {
    let (client, name) = database("reconcile_vanished_command").await;
    let (store, agent, command, execution) = working(&client, &name, 40, false).await;
    let id = &command.receipt.envelope.command_id;
    let lane_filter = doc! {"_id": agent.id.as_str()};
    let lane = store
        .agent_command_orders
        .find_one(lane_filter.clone())
        .await
        .unwrap()
        .unwrap();
    let filter = doc! {"_id": id.as_str()};
    let collection = store.agent_commands.name().to_owned();
    let database = name.clone();
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let mut options = ClientOptions::parse(&uri).await.unwrap();
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        let CommandEvent::Started(event) = event else {
            return;
        };
        // The first transactional read gives the deletion a deterministic boundary
        // after the worker has loaded the command and before Mongo takes its snapshot.
        if event.command_name == "find"
            && event.command.get_str("find").ok() == Some(collection.as_str())
            && event.command.get_bool("startTransaction").ok() == Some(true)
            && event.command.get_document("filter").ok() == Some(&filter)
        {
            std::thread::scope(|scope| {
                scope
                    .spawn(|| {
                        tokio::runtime::Builder::new_current_thread()
                            .enable_all()
                            .build()
                            .unwrap()
                            .block_on(async {
                                let client = Client::with_uri_str(&uri).await.unwrap();
                                let result = client
                                    .database(&database)
                                    .collection::<Document>(&collection)
                                    .delete_one(filter.clone())
                                    .await
                                    .unwrap();
                                assert_eq!(result.deleted_count, 1);
                            });
                    })
                    .join()
                    .unwrap();
            });
        }
    }));
    let monitored_client = Client::with_options(options).unwrap();
    let monitored = Arc::new(
        MongoSandboxStore::open(&monitored_client, &name)
            .await
            .unwrap(),
    );
    let worker = reconcile_worker(monitored, execution, "command-vanishes");
    let page = PageRequest::default();
    let discovered = worker.discover(&page).await.unwrap();
    assert_eq!(discovered.items.as_slice(), std::slice::from_ref(&command));
    let id = &discovered.items[0].receipt.envelope.command_id;
    let (log, _subscriber) = capture_reconciliation_log();
    assert_scheduled(worker.clone(), Some((id, Duration::ZERO))).await;

    assert_eq!(
        store.reconcile_command(id).await,
        Err(CommandLedgerError::NotFound)
    );
    assert_eq!(worker.run_scheduled(id).await, Ok(Duration::ZERO));
    assert_eq!(store.get_command(id).await.unwrap(), None);
    assert_eq!(
        store
            .agent_command_orders
            .find_one(lane_filter)
            .await
            .unwrap(),
        Some(lane)
    );
    assert_scheduled(worker, None).await;
    client.database(&name).drop().await.unwrap();

    assert_no_reconciliation_retry(&log);
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn restored_deleted_agent_settles_without_losing_dispatch_evidence() {
    use cma_core_store::agent_commands::command_review::RECONCILIATION_MARKER as FIELD;

    let (client, name) = database("reconcile_retained_deletion").await;
    let (store, agent, command, execution) =
        dispatched_fixture(&client, &name, 40, false, true).await;
    let id = &command.receipt.envelope.command_id;
    let agent_filter = doc! {"_id": agent.id.as_str()};
    let original = store
        .agents
        .find_one(agent_filter.clone())
        .await
        .unwrap()
        .unwrap();
    let lane = store
        .agent_command_orders
        .find_one(agent_filter.clone())
        .await
        .unwrap()
        .unwrap();
    let budget = budget_rows(&store).await;
    let reservation_id = format!("command:{}", id.as_str());
    let reservation = budget
        .iter()
        .find(|row| row.get_str("_id").ok() == Some(reservation_id.as_str()))
        .expect("dispatch must retain its command reservation")
        .get_document("record")
        .unwrap()
        .get_document("reservation")
        .unwrap();
    let reservation: layer2_core::budget::TurnReservation =
        mongodb::bson::deserialize_from_document(reservation.clone()).unwrap();
    assert!(reservation.reserved_units > 0);
    assert!(!reservation.settled);

    let worker = reconcile_worker(store.clone(), execution, "retained-deletion");
    let page = PageRequest::default();
    assert_eq!(
        worker.discover(&page).await.unwrap().items,
        vec![command.clone()]
    );
    assert_eq!(
        store
            .agents
            .delete_one(agent_filter.clone())
            .await
            .unwrap()
            .deleted_count,
        1
    );
    let (log, _subscriber) = capture_reconciliation_log();
    assert_scheduled(worker.clone(), Some((id, RECHECK_DELAY))).await;
    assert_eq!(store.get_command(id).await.unwrap(), Some(command.clone()));
    assert_eq!(
        store
            .agent_command_orders
            .find_one(agent_filter.clone())
            .await
            .unwrap(),
        Some(lane)
    );
    assert_eq!(budget_rows(&store).await, budget);

    store.agents.insert_one(original).await.unwrap();
    let deleted_at = layer2_core::now_rfc3339();
    let mut deleted = store.get_agent(&agent.id).await.unwrap().unwrap();
    let revision = deleted.revision;
    deleted.status = AgentStatus::Deleted;
    deleted.deleted_at = Some(deleted_at.clone());
    deleted.revision += 1;
    store.save_agent(revision, deleted).await.unwrap();
    let deletion = store
        .append_agent_log(&agent.id, deleted_at, AgentLogKind::Deleted)
        .await
        .unwrap();
    assert_eq!(
        store.agent_commands.update_one(
            doc! {"_id": id.as_str()},
            doc! {"$set": {format!("{FIELD}.retry_after"): mongodb::bson::DateTime::from_millis(0)}},
        ).await.unwrap().modified_count,
        1
    );
    assert_eq!(
        worker.discover(&page).await.unwrap().items,
        vec![command.clone()]
    );
    assert_scheduled(worker.clone(), Some((id, Duration::ZERO))).await;

    let settled = store.get_command(id).await.unwrap().unwrap();
    assert_eq!(settled.revision, command.revision + 1);
    assert_eq!(settled.status, AgentResponseStatus::Failed);
    assert_eq!(
        settled.work.failure.as_ref().unwrap().code,
        CommandFailureCode::RuntimeLost
    );
    assert_eq!(settled.work.dispatch, command.work.dispatch);
    let observation = settled.work.observation.as_ref().unwrap();
    assert_eq!(observation.delivery, AgentOperationDelivery::WriteConfirmed);
    assert_eq!(
        observation.delivery,
        command.work.observation.as_ref().unwrap().delivery
    );
    assert_eq!(observation.event_cursor, deletion.seq);
    assert_eq!(budget_rows(&store).await, budget);
    assert_scheduled(worker.clone(), None).await;
    assert_eq!(worker.run_scheduled(id).await, Ok(Duration::ZERO));
    assert_eq!(store.get_command(id).await.unwrap(), Some(settled));
    assert_no_reconciliation_retry(&log);
    client.database(&name).drop().await.unwrap();
}

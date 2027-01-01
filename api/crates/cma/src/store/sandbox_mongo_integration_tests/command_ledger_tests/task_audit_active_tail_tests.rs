use super::*;
use cma_conversation_service::agent_command_worker::AgentCommandWorker;
use layer2_core::sandbox::{AgentMessageAssembly, AgentUpdateRecorder, DurableAgentUpdateRecorder};
use layer3_adapter::{ConversationUpdate, PromptResponse, TurnStopReason};
use mongodb::{
    event::{command::CommandEvent, EventHandler},
    options::{ClientOptions, ReadConcern},
};
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    Arc,
};

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn task_audit_active_tail_reuses_only_its_pinned_snapshot_after_an_append() {
    let (_, name) = database("audit_active_tail").await;
    let mut options = ClientOptions::parse(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    let active = Arc::new(AtomicBool::new(false));
    let ranges = Arc::new(AtomicUsize::new(0));
    let (measuring, observed_ranges) = (active.clone(), ranges.clone());
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        let CommandEvent::Started(event) = event else {
            return;
        };
        if measuring.load(Ordering::Relaxed)
            && event.command.get_str("find").ok() == Some("agent_log")
            && event.command.get_document("filter").is_ok_and(|filter| {
                filter
                    .get_document("seq")
                    .is_ok_and(|range| range.contains_key("$gte"))
            })
        {
            observed_ranges.fetch_add(1, Ordering::Relaxed);
        }
    }));
    let client = Client::with_options(options).unwrap();
    let writer_client = Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    let (store, agent, parent, execution, _, _) = execution_tests::composed_with_history(
        &writer_client,
        &name,
        Arc::new(layer2_core::sandbox::FixedSandboxCredentialPrerequisite::Ready),
        active_sandbox("sbx_commands"),
        Some((512, true)),
    )
    .await;
    index(&store).await;
    let worker = AgentCommandWorker::new(store.clone(), execution, "audit-tail".into()).unwrap();
    let mut last = None;
    for i in 0..8 {
        let current = store.get_agent(&agent.id).await.unwrap().unwrap();
        let admitted = record(
            store
                .reserve_command(work_tests::live_request(
                    &current,
                    &parent,
                    &format!("tail-{i}"),
                ))
                .await
                .unwrap(),
        );
        let id = admitted.receipt.envelope.command_id;
        worker.run_one(&id).await.unwrap();
        if i < 7 {
            finish(&store, &agent.id, &id).await;
        }
        set_admission(&store, &id).await;
        last = Some(id);
    }
    let last = last.unwrap();
    let working = store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(working.status, AgentStatus::Working);
    let captured = execution_tests::adopt_log_fixture(
        &store,
        &working,
        layer2_core::sandbox::AgentLogKind::ConversationGap { frames: 1 },
    )
    .await;
    let reader = MongoSandboxStore::audit_handles(&client, &name);
    let selected = selection();
    let before = task_audit::observe(&reader, &selected)
        .await
        .unwrap()
        .metrics();
    metric(&before, "audit_tasks", ",result=\"verified_terminal\"", 7);
    metric(&before, "audit_tasks", ",result=\"unfinished\"", 1);

    let mut session = client.start_session().await.unwrap();
    session
        .start_transaction()
        .read_concern(ReadConcern::snapshot())
        .await
        .unwrap();
    let agent_row = doc! {"_id": agent.id.as_str()};
    let old = reader
        .agents
        .find_one(agent_row.clone())
        .session(&mut session)
        .await
        .unwrap()
        .unwrap();
    let old_head = old.get_i64("last_seq").unwrap();
    assert_eq!(old_head, captured.conversation.last_seq as i64);

    // The second client publishes the terminal and settles the last command
    // after the sampler snapshot has observed the original Agent.
    finish(&store, &agent.id, &last).await;
    let fresh = store.get_agent(&agent.id).await.unwrap().unwrap();
    assert!(fresh.conversation.last_seq > captured.conversation.last_seq);

    let observed = layer2_core::seconds_from_rfc3339("2026-11-13T00:00:00Z").unwrap();
    active.store(true, Ordering::Relaxed);
    let pinned = task_audit::read_fixture_snapshot(&reader, &selected, observed, &mut session)
        .await
        .unwrap()
        .metrics();
    active.store(false, Ordering::Relaxed);
    assert_eq!(
        ranges.load(Ordering::Relaxed),
        1,
        "one range for eight commands"
    );
    metric(&pinned, "audit_tasks", ",result=\"verified_terminal\"", 7);
    metric(&pinned, "audit_tasks", ",result=\"unfinished\"", 1);
    assert_eq!(
        reader
            .agents
            .find_one(agent_row)
            .session(&mut session)
            .await
            .unwrap(),
        Some(old),
    );
    session.abort_transaction().await.unwrap();
    let after = task_audit::observe(&reader, &selected)
        .await
        .unwrap()
        .metrics();
    metric(&after, "audit_tasks", ",result=\"verified_terminal\"", 8);
    metric(&after, "audit_tasks", ",result=\"unfinished\"", 0);
    client.database(&name).drop().await.unwrap();
}

async fn finish(store: &Arc<MongoSandboxStore>, agent: &AgentId, id: &AgentCommandId) {
    let working = store.get_agent(agent).await.unwrap().unwrap();
    DurableAgentUpdateRecorder::new(store.clone())
        .record_update(
            agent,
            working.conversation.runtime_generation.unwrap(),
            &mut AgentMessageAssembly::default(),
            &ConversationUpdate::TurnEnded(PromptResponse::new(TurnStopReason::EndTurn)),
            layer2_core::now_rfc3339(),
        )
        .await
        .unwrap();
    assert_eq!(
        store.reconcile_command(id).await.unwrap().status,
        AgentResponseStatus::Completed
    );
}

async fn set_admission(store: &MongoSandboxStore, id: &AgentCommandId) {
    let mut command = store.get_command(id).await.unwrap().unwrap();
    command.receipt.admitted_at = NOW.into();
    store
        .agent_commands
        .replace_one(
            doc! {"_id": id.as_str()},
            crate::store::agent_commands::command_document(&command).unwrap(),
        )
        .await
        .unwrap();
}

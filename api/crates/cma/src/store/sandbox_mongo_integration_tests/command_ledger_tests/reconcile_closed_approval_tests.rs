use super::*;
use crate::store::agent_log_segments::{self as segments, mongo_tests::fixtures};

async fn install_certified(
    store: &MongoSandboxStore,
    mut agent: Agent,
    with_approval: bool,
    close: Option<AgentLogKind>,
) -> Agent {
    let filter = doc! {"agent_id":agent.id.as_str()};
    let documents: Vec<Document> = store
        .agent_log
        .find(filter.clone())
        .sort(doc! {"seq":1})
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap();
    let mut rows = documents
        .iter()
        .map(|row| crate::store::agent_log::read_entry(row).unwrap())
        .collect::<Vec<_>>();
    let mut append = |kind| {
        rows.push(AgentLogEntry {
            agent_id: agent.id.clone(),
            seq: rows.len() as u64 + 1,
            appended_at: layer2_core::now_rfc3339(),
            kind,
        });
    };
    if with_approval {
        append(AgentLogKind::ApprovalRequested {
            approval_id: "synthetic-approval".into(),
            action: Some("test".into()),
            detail: None,
            runtime_locator: None,
        });
    }
    if let Some(close) = close {
        if matches!(close, AgentLogKind::Deleted) {
            agent.status = AgentStatus::Deleted;
            agent.deleted_at = Some(layer2_core::now_rfc3339());
        } else {
            agent.conversation.active_turn = None;
        }
        append(close);
    }
    append(AgentLogKind::ModeChanged {
        mode: "test".into(),
    });
    store.agent_log.delete_many(filter).await.unwrap();
    store
        .agents
        .delete_one(doc! {"_id":agent.id.as_str()})
        .await
        .unwrap();
    // Seal the close row so the reader must prove its incarnation and bytes.
    let width = rows.len() as i64 - 1;
    let (agent, rows) = fixtures::install(store, agent, rows, 1, width).await;
    fixtures::certify(store, &agent, &rows).await;
    let db = store.client.database(&store.agents.namespace().db);
    let head = segments::Head::read(
        db.collection::<Document>(segments::HEADS)
            .find_one(doc! {"_id":agent.id.as_str()})
            .await
            .unwrap()
            .unwrap(),
    )
    .unwrap();
    let mut state = AgentLogProjectionState::default();
    let mut evidence = std::collections::BTreeMap::new();
    for row in &rows {
        let changes = state
            .observe(&agent, row, AgentLogProjectionState::queued_owner(row))
            .unwrap();
        for change in changes {
            let doc = segments::projection::plan(&head, change).unwrap();
            evidence.insert(doc.get_str("_id").unwrap().to_owned(), doc);
        }
    }
    db.collection::<Document>(segments::EVIDENCE)
        .insert_many(evidence.into_values())
        .await
        .unwrap();
    agent
}

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn certified_closure_preserves_approval_delivery_and_terminal_precedence() {
    for (with_approval, deleted, completed) in [
        (false, true, false),
        (true, true, false),
        (true, false, false),
        (true, false, true),
    ] {
        let (client, name) = database("reconcile_closed_approval").await;
        let (store, agent, command, _) = working(&client, &name, 40, false).await;
        let agent = store.get_agent(&agent.id).await.unwrap().unwrap();
        let dispatch = command.work.dispatch.as_ref().unwrap();
        let close = if deleted {
            Some(AgentLogKind::Deleted)
        } else if completed {
            Some(AgentLogKind::TurnCompleted {
                turn_sequence: dispatch.turn_sequence,
            })
        } else {
            None
        };
        let agent = install_certified(&store, agent, with_approval, close).await;
        let id = &command.receipt.envelope.command_id;
        let lane_filter = doc! {"_id":agent.id.as_str()};
        if deleted && with_approval {
            let mut successor = dispatch.claim.clone();
            successor.command_id = AgentCommandId::generate();
            successor.fence += 1;
            let lease = CommandLease {
                claim: successor,
                expires_at: "2030-01-01T00:00:00Z".into(),
            };
            store
                .agent_command_orders
                .update_one(
                    lane_filter.clone(),
                    doc! {"$set": {
                        "last_order": command.receipt.agent_order as i64 + 1,
                        "next_fence": lease.claim.fence as i64 + 1,
                        "lease": mongodb::bson::serialize_to_document(&lease).unwrap(),
                    }},
                )
                .await
                .unwrap();
        }
        let lane = store
            .agent_command_orders
            .find_one(lane_filter.clone())
            .await
            .unwrap();
        let settled = store.reconcile_command(id).await.unwrap();
        let expected = if deleted {
            AgentResponseStatus::Failed
        } else if completed {
            AgentResponseStatus::Completed
        } else {
            AgentResponseStatus::WaitingAction
        };
        assert_eq!(settled.status, expected);
        assert_eq!(settled.work.dispatch, command.work.dispatch);
        let observation = settled.work.observation.as_ref().unwrap();
        assert_eq!(observation.delivery, AgentOperationDelivery::WriteConfirmed);
        assert_eq!(observation.event_cursor, agent.conversation.last_seq);
        if deleted {
            assert_eq!(
                settled.work.failure.as_ref().unwrap().code,
                CommandFailureCode::RuntimeLost
            );
        }
        assert_eq!(store.reconcile_command(id).await.unwrap(), settled);
        if deleted && with_approval {
            assert_eq!(
                store
                    .agent_command_orders
                    .find_one(lane_filter)
                    .await
                    .unwrap(),
                lane
            );
        }
        client.database(&name).drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn certified_lifecycle_close_refuses_a_projection_from_another_incarnation() {
    let (client, name) = database("reconcile_closed_incarnation").await;
    let (store, agent, command, _) = working(&client, &name, 40, false).await;
    let agent = store.get_agent(&agent.id).await.unwrap().unwrap();
    let agent = install_certified(&store, agent, true, Some(AgentLogKind::Deleted)).await;
    let db = client.database(&name);
    db.collection::<Document>(segments::PROJECTIONS)
        .update_one(
            doc! {"_id":agent.id.as_str()},
            doc! {"$set":{"incarnation":"0".repeat(64)}},
        )
        .await
        .unwrap();
    let id = &command.receipt.envelope.command_id;
    assert_eq!(store.reconcile_command(id).await.unwrap(), command);
    let row = store
        .agent_commands
        .find_one(doc! {"_id":id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        row.get_document(FIELD).unwrap().get_str("reason").unwrap(),
        "evidence_read"
    );
    db.drop().await.unwrap();
}

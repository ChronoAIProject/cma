use super::*;
use mongodb::bson::RawDocumentBuf;

async fn replace_turn_origin(
    store: &MongoSandboxStore,
    command: &AdmittedAgentCommand,
) -> (Document, Document) {
    let dispatch = command.work.dispatch.as_ref().unwrap();
    let filter = doc! {
        "agent_id": dispatch.claim.agent_id.as_str(),
        "seq": dispatch.turn_sequence as i64,
    };
    let original = store
        .agent_log
        .find_one(filter.clone())
        .await
        .unwrap()
        .unwrap();
    let mut entry = crate::store::agent_log::read_entry(&original).unwrap();
    let AgentLogKind::TurnStarted { origin_key, .. } = &mut entry.kind else {
        panic!("expected the dispatch's turn start");
    };
    *origin_key = Some("command:other".into());
    let contradicted = crate::store::agent_log::log_document(&entry).unwrap();
    store
        .agent_log
        .replace_one(filter.clone(), contradicted)
        .await
        .unwrap();
    (filter, original)
}

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn both_legacy_readers_park_the_same_turn_origin_contradiction() {
    for bounded in [false, true] {
        let (client, name) = database("reconcile_turn_contradiction").await;
        let (store, _, command, _) = working(&client, &name, 40, bounded).await;
        let (filter, _) = replace_turn_origin(&store, &command).await;
        let log = store.agent_log.clone_with_type::<RawDocumentBuf>();
        let before = log.find_one(filter.clone()).await.unwrap().unwrap();
        let id = &command.receipt.envelope.command_id;
        assert_eq!(store.reconcile_command(id).await.unwrap(), command);
        let row = store
            .agent_commands
            .find_one(doc! {"_id": id.as_str()})
            .await
            .unwrap()
            .unwrap();
        let marker = row.get_document(FIELD).unwrap();
        assert_eq!(marker.get_str("reason").unwrap(), "invalid_evidence");
        assert!(marker.get_bool("parked").unwrap());
        let after = log.find_one(filter).await.unwrap().unwrap();
        assert_eq!(after.as_bytes(), before.as_bytes());
        client.database(&name).drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn row_only_repair_conflicts_with_a_legacy_park_from_an_older_snapshot() {
    let (client, name) = database("reconcile_row_repair_race").await;
    let (store, agent, command, _) = working(&client, &name, 40, true).await;
    let (filter, original) = replace_turn_origin(&store, &command).await;
    let mut session = client.start_session().await.unwrap();
    start_transaction(&mut session).await.unwrap();
    let prior = store
        .agent_log
        .find_one(filter.clone())
        .session(&mut session)
        .await
        .unwrap()
        .unwrap();
    assert_ne!(prior, original);
    // The operator replaces only the point that disagreed with this dispatch.
    store
        .agent_log
        .replace_one(filter.clone(), original.clone())
        .await
        .unwrap();
    let id = &command.receipt.envelope.command_id;
    let result = crate::store::agent_commands::reconcile::apply(&store, id, &mut session).await;
    assert!(matches!(
        result,
        Err(crate::store::agent_commands::ApplyError::Driver(_))
    ));
    session.abort_guarded().await.unwrap();
    let row = store
        .agent_commands
        .find_one(doc! {"_id": id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert!(!row.contains_key(FIELD));
    assert_eq!(
        store.agent_log.find_one(filter).await.unwrap(),
        Some(original)
    );
    publish_terminal(&store, &agent, &command).await;
    let settled = store.reconcile_command(id).await.unwrap();
    assert_eq!(settled.status, AgentResponseStatus::Completed);
    assert_eq!(settled.work.dispatch, command.work.dispatch);
    client.database(&name).drop().await.unwrap();
}

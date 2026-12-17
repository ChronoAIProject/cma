use super::*;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn automatic_dispatch_prevents_a_stale_click_from_stopping_the_new_turn() {
    let (client, name) = database("send_now_after_dispatch").await;
    let (store, agent, control, active) = composed(&name, &client).await;
    let selected = enqueue(&store, &agent, "selected", 8).await;
    let request = send(&control, &selected, ORIGINAL);
    let ready = finish(&store, &agent, &active).await;
    let claim = store
        .claim_next_command(claim_request(
            &ready,
            "ordinary-dispatch",
            &layer2_core::now_rfc3339(),
        ))
        .await
        .unwrap()
        .unwrap()
        .work
        .lease
        .unwrap()
        .claim;
    assert_eq!(claim.command_id, selected.receipt.envelope.command_id);
    let parent = store.get_sandbox(&agent.sandbox_id).await.unwrap().unwrap();
    store
        .commit_agent_conversation(message_mutation(&ready, &parent, &claim))
        .await
        .unwrap();
    let current = store.get_command(&claim.command_id).await.unwrap().unwrap();
    assert!(current.work.dispatch.as_ref().unwrap().turn_sequence > control.target.turn_sequence);
    let before = snapshot(&store).await;
    assert_eq!(
        store.reserve_queued_interrupt(request).await.unwrap_err(),
        CommandLedgerError::NotAdmissible,
    );
    assert_eq!(snapshot(&store).await, before);
    store
        .release_command_claim(&claim, layer2_core::now_rfc3339())
        .await
        .unwrap();
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn only_one_queued_input_can_replace_the_same_turn_across_replicas() {
    for same_source in [false, true] {
        let (client, name) = database("send_now_race").await;
        let (store, agent, control, _) = composed(&name, &client).await;
        let peer = MongoSandboxStore::open(&client, &name).await.unwrap();
        let first = enqueue(&store, &agent, "first", 8).await;
        let second = enqueue(&store, &agent, "second", 8).await;
        let mut other = control.clone();
        other.command.key_sha256 = command_key_digest("another-click").unwrap();
        let selected = if same_source { &first } else { &second };
        let (one, two) = tokio::join!(
            store.reserve_queued_interrupt(send(&control, &first, ORIGINAL)),
            peer.reserve_queued_interrupt(send(&other, selected, ORIGINAL)),
        );
        let (accepted, untouched) = match (one, two) {
            (Ok(accepted), Err(CommandLedgerError::Conflict)) => (accepted, second),
            (Err(CommandLedgerError::Conflict), Ok(accepted)) => {
                (accepted, if same_source { second } else { first })
            }
            result => panic!("expected a single successor, got {result:?}"),
        };
        assert_eq!(accepted.response.status, AgentResponseStatus::Cancelled);
        assert_eq!(
            peer.list_queued_inputs(&agent.id).await.unwrap(),
            vec![untouched.clone(), accepted.pair.message]
        );
        assert_eq!(
            store.agent_commands.count_documents(doc! {}).await.unwrap(),
            5
        );
        assert_eq!(
            store
                .command_authorization_audits
                .count_documents(doc! {})
                .await
                .unwrap(),
            2
        );
        other.command.key_sha256 = command_key_digest("after-admission").unwrap();
        let before = snapshot(&store).await;
        assert_eq!(
            store
                .reserve_queued_interrupt(send(&other, &untouched, ORIGINAL))
                .await
                .unwrap_err(),
            CommandLedgerError::Conflict,
        );
        assert_eq!(snapshot(&store).await, before);
        client.database(&name).drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn editing_or_removing_the_input_competes_atomically_with_send_now() {
    for edit in [false, true] {
        let (client, name) = database("send_now_or_modify").await;
        let (store, agent, control, _) = composed(&name, &client).await;
        let peer = MongoSandboxStore::open(&client, &name).await.unwrap();
        let selected = enqueue(&store, &agent, "selected", 8).await;
        let cancellation = cancel(&control, &agent, &selected);
        let (sent, modified) = tokio::join!(
            store.reserve_queued_interrupt(send(&control, &selected, ORIGINAL)),
            async {
                if edit {
                    let request = QueuedInputReservation {
                        cancellation,
                        text: EDITED.into(),
                    };
                    match peer.edit_queued_input(request).await.unwrap() {
                        QueuedInputOutcome::Applied(result) => Some(result.response),
                        QueuedInputOutcome::NotAdmitted => None,
                        QueuedInputOutcome::StaleObservation => panic!("agent did not change"),
                    }
                } else {
                    match peer.cancel_queued_response(cancellation).await.unwrap() {
                        QueuedCancellationOutcome::Applied(result) => Some(result.response),
                        QueuedCancellationOutcome::NotAdmitted => None,
                    }
                }
            },
        );
        let stored = store
            .get_command(&selected.receipt.envelope.command_id)
            .await
            .unwrap()
            .unwrap();
        let queue = store.list_queued_inputs(&agent.id).await.unwrap();
        assert_eq!(stored.revision, selected.revision + 1);
        let count = match (sent, modified) {
            (Ok(accepted), None) => {
                assert_eq!(stored, accepted.response);
                assert_eq!(queue, vec![accepted.pair.message]);
                4
            }
            (Err(CommandLedgerError::Conflict), Some(changed)) => {
                assert_eq!(stored, changed);
                if edit {
                    assert_eq!(stored.queued_input.as_ref().unwrap().text, EDITED);
                    assert_eq!(queue, vec![stored]);
                } else {
                    assert_eq!(stored.status, AgentResponseStatus::Cancelled);
                    assert!(queue.is_empty());
                }
                3
            }
            result => panic!("expected one committed operation, got {result:?}"),
        };
        assert_eq!(
            store.agent_commands.count_documents(doc! {}).await.unwrap(),
            count
        );
        assert_eq!(
            store
                .command_authorization_audits
                .count_documents(doc! {})
                .await
                .unwrap(),
            count - 2
        );
        client.database(&name).drop().await.unwrap();
    }
}

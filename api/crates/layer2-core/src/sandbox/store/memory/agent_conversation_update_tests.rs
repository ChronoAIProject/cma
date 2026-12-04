use super::*;

#[tokio::test]
async fn incremental_writer_finishes_a_retained_legacy_message_without_a_partial_delta() {
    let (store, working, recorder) = working_agent().await;
    let legacy = DurableAgentUpdateRecorder::for_legacy_message_tests(Arc::new(store.clone()));
    legacy
        .record_update(
            &working.id,
            1,
            &mut AgentMessageAssembly::default(),
            &message_chunk("old", "saved "),
            NOW.into(),
        )
        .await
        .unwrap();

    let mut assembly = AgentMessageAssembly::default();
    let continued = recorder
        .record_update(
            &working.id,
            1,
            &mut assembly,
            &message_chunk("old", "answer"),
            NOW.into(),
        )
        .await
        .unwrap();
    assert!(continued.appended.is_empty());

    let next = recorder
        .record_update(
            &working.id,
            1,
            &mut assembly,
            &message_chunk("new", "next answer"),
            NOW.into(),
        )
        .await
        .unwrap();
    assert!(matches!(
        next.appended.as_slice(),
        [
            AgentLogEntry { kind: AgentLogKind::AgentMessage { content: full }, .. },
            AgentLogEntry { kind: AgentLogKind::AgentMessageDelta { offset: 0, content: delta }, .. },
        ] if full == "saved answer" && delta == "next answer"
    ));
}

#[tokio::test]
async fn chunks_stay_live_until_complete_messages_can_be_committed_in_order() {
    let (store, working, _) = working_agent().await;
    let recorder = DurableAgentUpdateRecorder::for_legacy_message_tests(Arc::new(store.clone()));
    let mut assembly = AgentMessageAssembly::default();

    let first = recorder
        .record_update(
            &working.id,
            1,
            &mut assembly,
            &message_chunk("message-1", "first "),
            NOW.into(),
        )
        .await
        .unwrap();
    let second = recorder
        .record_update(
            &working.id,
            1,
            &mut assembly,
            &message_chunk("message-1", "answer"),
            NOW.into(),
        )
        .await
        .unwrap();

    assert!(first.appended.is_empty());
    assert!(second.appended.is_empty());
    assert_eq!(assembly.content, "first answer");
    assert_eq!(
        store.get_agent(&working.id).await.unwrap(),
        Some(working.clone())
    );

    let boundary = recorder
        .record_update(
            &working.id,
            1,
            &mut assembly,
            &message_chunk("message-2", "second answer"),
            NOW.into(),
        )
        .await
        .unwrap();
    assert!(matches!(
        boundary.appended.as_slice(),
        [AgentLogEntry {
            kind: AgentLogKind::AgentMessage { content },
            ..
        }] if content == "first answer"
    ));
    assert_eq!(assembly.content, "second answer");
    assert!(assembly.prompt_evidence);

    let terminal = recorder
        .record_update(&working.id, 1, &mut assembly, &turn_ended(), NOW.into())
        .await
        .unwrap();
    assert!(terminal.turn_closed);
    assert!(assembly.is_empty());
    assert!(matches!(
        terminal.appended.as_slice(),
        [
            AgentLogEntry {
                kind: AgentLogKind::AgentMessage { content },
                ..
            },
            AgentLogEntry {
                kind: AgentLogKind::TurnCompleted { .. },
                ..
            },
            AgentLogEntry {
                kind: AgentLogKind::StatusChanged {
                    to: AgentStatus::Ready,
                    ..
                },
                ..
            }
        ] if content == "second answer"
    ));
    let stored = store.get_agent(&working.id).await.unwrap().unwrap();
    assert_eq!(stored.status, AgentStatus::Ready);
    assert_eq!(stored.conversation.active_turn, None);
}

#[tokio::test]
async fn first_message_progresses_from_write_confirmation_to_completion() {
    let (store, agent) = ready_agent(Some("Inspect the proof.")).await;
    let mutation = begin_first_message(&store, agent);
    let working = mutation.agent.clone();
    store.commit_agent_conversation(mutation).await.unwrap();
    let recorder = DurableAgentUpdateRecorder::new(Arc::new(store.clone()));
    let mut assembly = AgentMessageAssembly::default();

    let observed = recorder
        .record_update(
            &working.id,
            1,
            &mut assembly,
            &message_chunk("reply", "Done."),
            NOW.into(),
        )
        .await
        .unwrap();
    assert!(matches!(
        observed.appended.as_slice(),
        [
            AgentLogEntry {
                kind: AgentLogKind::FirstMessageChanged {
                    state: FirstMessageDelivery::ExecutionObserved,
                    ..
                },
                ..
            },
            AgentLogEntry {
                kind: AgentLogKind::AgentMessageDelta { offset: 0, .. },
                ..
            }
        ]
    ));
    let observed_agent = store.get_agent(&working.id).await.unwrap().unwrap();
    assert_eq!(
        observed_agent.conversation.first_message.unwrap().state,
        FirstMessageDelivery::ExecutionObserved
    );

    recorder
        .record_update(&working.id, 1, &mut assembly, &turn_ended(), NOW.into())
        .await
        .unwrap();
    let completed = store.get_agent(&working.id).await.unwrap().unwrap();
    assert_eq!(
        completed.conversation.first_message.unwrap().state,
        FirstMessageDelivery::Completed
    );
    assert_eq!(completed.status, AgentStatus::Ready);
}

#[tokio::test]
async fn recorder_rejects_stale_generations_without_touching_live_assembly() {
    let (store, working, recorder) = working_agent().await;
    let mut assembly = AgentMessageAssembly::default();

    assert_eq!(
        recorder
            .record_update(
                &working.id,
                2,
                &mut assembly,
                &message_chunk("reply", "ignored"),
                NOW.into(),
            )
            .await,
        Err(AgentConversationError::StaleGeneration)
    );
    assert!(assembly.is_empty());
    assert_eq!(store.get_agent(&working.id).await.unwrap(), Some(working));
}

#[tokio::test]
async fn recorder_rejects_updates_after_stop_or_delete_without_mutation() {
    for status in [AgentStatus::Stopped, AgentStatus::Deleted] {
        for update in [
            ConversationUpdate::Lost { frames: 2 },
            ConversationUpdate::SignInRequired {
                url: "https://signin.example/device".into(),
                code: Some("ABCD".into()),
                message: Some("Sign in".into()),
            },
        ] {
            let (store, mut terminal) = ready_agent(None).await;
            terminal.status = status;
            terminal.stop_reason = Some(AgentStopReason::Owner);
            terminal.stopped_at = Some(NOW.into());
            terminal.deleted_at = (status == AgentStatus::Deleted).then(|| NOW.into());
            terminal.updated_at = NOW.into();
            let expected_revision = terminal.revision;
            terminal.revision += 1;
            store
                .save_agent(expected_revision, terminal.clone())
                .await
                .unwrap();
            let logs_before = store.agent_log(&terminal.id, 0, 200).await.unwrap();
            let recorder = DurableAgentUpdateRecorder::new(Arc::new(store.clone()));
            let mut assembly = AgentMessageAssembly::default();

            assert_eq!(
                recorder
                    .record_update(&terminal.id, 1, &mut assembly, &update, NOW.into(),)
                    .await,
                Err(AgentConversationError::InvalidState(
                    "conversation updates require a live agent"
                ))
            );
            assert!(assembly.is_empty());
            assert_eq!(store.get_agent(&terminal.id).await.unwrap(), Some(terminal));
            assert_eq!(
                store
                    .agent_log(&logs_before[0].agent_id, 0, 200)
                    .await
                    .unwrap(),
                logs_before
            );
        }
    }
}

#[tokio::test]
async fn approval_requests_wait_and_can_be_reconstructed_after_restart() {
    let (store, working, recorder) = working_agent().await;
    let mut assembly = AgentMessageAssembly::default();
    let request = PermissionRequest {
        id: "approval-1".into(),
        locator: Some(PermissionLocator::new("runtime-route-1")),
        request: RequestPermissionRequest::new(
            "conversation-1",
            ToolCallUpdate::new("call-1", ToolCallUpdateFields::new().title("Run checks")),
            vec![PermissionOption::new(
                "allow-once",
                "Allow once",
                PermissionOptionKind::AllowOnce,
            )],
        ),
    };

    recorder
        .record_update(
            &working.id,
            1,
            &mut assembly,
            &ConversationUpdate::Asked(request),
            NOW.into(),
        )
        .await
        .unwrap();
    assert_eq!(
        store.get_agent(&working.id).await.unwrap().unwrap().status,
        AgentStatus::WaitingApproval
    );

    drop(recorder);
    let restarted_store = store.clone();
    let pending = restarted_store
        .pending_agent_approvals(&working.id)
        .await
        .unwrap();
    assert!(matches!(
        pending.as_slice(),
        [AgentLogEntry {
            kind: AgentLogKind::ApprovalRequested { approval_id, .. },
            ..
        }] if approval_id == "approval-1"
    ));
}

#[tokio::test]
async fn concurrent_approval_requests_preserve_the_recorder_and_each_pending_identity() {
    let (store, working, recorder) = working_agent().await;
    let mut assembly = AgentMessageAssembly::default();
    for id in ["approval-1", "approval-2"] {
        let request = PermissionRequest {
            id: id.into(),
            locator: Some(PermissionLocator::new(format!("route-{id}"))),
            request: RequestPermissionRequest::new(
                "conversation-1",
                ToolCallUpdate::new(id, ToolCallUpdateFields::new().title("Read guidance")),
                vec![PermissionOption::new(
                    "allow-once",
                    "Allow once",
                    PermissionOptionKind::AllowOnce,
                )],
            ),
        };
        recorder
            .record_update(
                &working.id,
                1,
                &mut assembly,
                &ConversationUpdate::Asked(request),
                NOW.into(),
            )
            .await
            .unwrap();
    }
    assert_eq!(
        store.get_agent(&working.id).await.unwrap().unwrap().status,
        AgentStatus::WaitingApproval
    );
    let pending = store.pending_agent_approvals(&working.id).await.unwrap();
    assert_eq!(pending.len(), 2);
    assert_eq!(
        store
            .agent_log(&working.id, 0, 200)
            .await
            .unwrap()
            .iter()
            .filter(|entry| matches!(
                entry.kind,
                AgentLogKind::StatusChanged {
                    to: AgentStatus::WaitingApproval,
                    ..
                }
            ))
            .count(),
        1
    );
    recorder
        .record_update(
            &working.id,
            1,
            &mut assembly,
            &message_chunk("reply", "Both requests are visible."),
            NOW.into(),
        )
        .await
        .unwrap();
    assert_eq!(assembly.content, "Both requests are visible.");
}

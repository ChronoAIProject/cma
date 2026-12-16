use super::*;
use identity_tests::identity_terminal;

const REPLY: &str = "Original turn reply";

fn prepublication_failure() -> SandboxStoreError {
    SandboxStoreError::AgentMessageUpdateUnpublished(
        "simulated Agent log adoption preflight failure".into(),
    )
}

async fn stage_reply(recorder: &DurableAgentUpdateRecorder, id: &AgentId) -> AgentMessageAssembly {
    let mut assembly = AgentMessageAssembly::default();
    recorder
        .record_output(
            id,
            1,
            &mut assembly,
            &retained(1, Some(message_chunk("reply", REPLY))),
            NOW.into(),
        )
        .await
        .unwrap();
    assembly
}

fn assert_original_turn_reply(logs: &[AgentLogEntry], turn: u64) {
    assert!(logs.iter().any(|entry| {
        entry.seq == turn
            && matches!(entry.kind, AgentLogKind::TurnStarted { turn_sequence, .. } if turn_sequence == turn)
    }));
    let entries: Vec<_> = logs
        .iter()
        .filter(|entry| {
            matches!(
                entry.kind,
                AgentLogKind::AgentMessage { .. } | AgentLogKind::TurnCompleted { .. }
            )
        })
        .collect();
    let [message, completed] = entries.as_slice() else {
        panic!("expected one assistant message and one completion, got {entries:?}");
    };
    assert_eq!(
        message.kind,
        AgentLogKind::AgentMessage {
            content: REPLY.into()
        }
    );
    assert_eq!(
        completed.kind,
        AgentLogKind::TurnCompleted {
            turn_sequence: turn
        }
    );
    assert!(turn < message.seq && message.seq < completed.seq);
}

#[tokio::test]
async fn prepublication_failure_recovers_original_turn_after_connection_publication() {
    let (store, working, recorder) = working_agent().await;
    let id = &working.id;
    let turn = working.conversation.active_turn.unwrap();
    let mut assembly = stage_reply(&recorder, id).await;
    let before = store.agent_message_snapshot(id).await.unwrap().unwrap();
    let logs = store.agent_log(id, 0, 200).await.unwrap();
    let recorder = DurableAgentUpdateRecorder::new(Arc::new(LostCommitReply {
        store: store.clone(),
        fail_next: AtomicBool::new(false),
        publication_error: std::sync::Mutex::new(Some(prepublication_failure())),
        advance_on_read: AtomicBool::new(false),
        publish_on_commit: AtomicBool::new(false),
    }));
    let terminal = retained(2, Some(identity_terminal(&working)));
    let ConversationUpdate::RuntimeOutput { receipt, .. } = &terminal else {
        unreachable!("retained terminal must carry a receipt");
    };

    assert!(matches!(
        recorder
            .record_output(id, 1, &mut assembly, &terminal, NOW.into())
            .await,
        Err(AgentConversationError::Unavailable(detail))
            if detail.contains("simulated Agent log adoption preflight failure")
    ));
    assert_eq!(
        store.agent_message_snapshot(id).await.unwrap(),
        Some(before.clone())
    );
    assert_eq!(store.agent_log(id, 0, 200).await.unwrap(), logs);

    anchor_tests::publish_connection(&store, id).await;
    let advanced = store.agent_message_snapshot(id).await.unwrap().unwrap();
    assert!(advanced.agent.conversation.last_seq > before.agent.conversation.last_seq);
    assert_eq!(advanced.agent.conversation.active_turn, Some(turn));
    assert_eq!(advanced.agent.conversation.runtime_generation, Some(1));
    assert_eq!(advanced.checkpoint.unwrap().output.unwrap().cursor, 1);

    let recovered = recorder
        .record_output(id, 1, &mut assembly, &terminal, NOW.into())
        .await
        .expect("a failed preflight must allow exact retry on the same active turn");
    assert_eq!(recovered.committed.as_ref(), Some(&receipt.source));
    assert!(recovered.outcome.turn_closed);
    let committed = store.agent_message_snapshot(id).await.unwrap().unwrap();
    assert_eq!(committed.agent.conversation.active_turn, None);
    assert_eq!(
        committed.checkpoint.as_ref().unwrap().output.as_ref(),
        Some(&receipt.source)
    );
    let replay = recorder
        .record_output(id, 1, &mut assembly, &terminal, NOW.into())
        .await
        .unwrap();
    assert_eq!(replay.committed.as_ref(), Some(&receipt.source));
    assert_eq!(
        store.agent_message_snapshot(id).await.unwrap(),
        Some(committed)
    );
    assert_original_turn_reply(&store.agent_log(id, 0, 200).await.unwrap(), turn);
}

#[tokio::test]
async fn ambiguous_commit_recovers_original_turn_receipt_after_next_turn_starts() {
    let (store, working, recorder) = working_agent().await;
    let id = &working.id;
    let turn = working.conversation.active_turn.unwrap();
    let mut assembly = stage_reply(&recorder, id).await;
    let recorder = DurableAgentUpdateRecorder::new(Arc::new(LostCommitReply {
        store: store.clone(),
        fail_next: AtomicBool::new(true),
        publication_error: Default::default(),
        advance_on_read: AtomicBool::new(false),
        publish_on_commit: AtomicBool::new(false),
    }));
    let terminal = retained(2, Some(identity_terminal(&working)));
    let ConversationUpdate::RuntimeOutput { receipt, .. } = &terminal else {
        unreachable!("retained terminal must carry a receipt");
    };

    assert!(matches!(
        recorder
            .record_output(id, 1, &mut assembly, &terminal, NOW.into())
            .await,
        Err(AgentConversationError::Unavailable(detail))
            if detail.contains("simulated lost commit reply")
    ));
    let committed = store.agent_message_snapshot(id).await.unwrap().unwrap();
    assert_eq!(committed.agent.conversation.active_turn, None);
    assert_eq!(
        committed.checkpoint.unwrap().output.as_ref(),
        Some(&receipt.source)
    );
    assert_original_turn_reply(&store.agent_log(id, 0, 200).await.unwrap(), turn);

    store
        .commit_agent_conversation(begin_turn(&store, committed.agent.clone()))
        .await
        .unwrap();
    let advanced = store.agent_message_snapshot(id).await.unwrap().unwrap();
    let next_turn = advanced.agent.conversation.active_turn.unwrap();
    assert!(next_turn > turn);
    assert!(advanced.agent.conversation.last_seq > committed.agent.conversation.last_seq);
    assert_eq!(advanced.agent.conversation.runtime_generation, Some(1));
    let logs = store.agent_log(id, 0, 200).await.unwrap();

    let mut altered = terminal.clone();
    let ConversationUpdate::RuntimeOutput {
        receipt: altered_receipt,
        ..
    } = &mut altered
    else {
        unreachable!("retained terminal must carry a receipt");
    };
    altered_receipt.source.payload_sha256 = "a".repeat(64);
    assert!(matches!(
        recorder
            .record_output(id, 1, &mut assembly, &altered, NOW.into())
            .await,
        Err(AgentConversationError::InvalidState(_))
    ));
    let replay = recorder
        .record_output(id, 1, &mut assembly, &terminal, NOW.into())
        .await
        .expect("the durable receipt must acknowledge the original turn after the head advances");
    assert_eq!(replay.committed.as_ref(), Some(&receipt.source));
    assert!(replay.outcome.appended.is_empty());
    assert!(!replay.outcome.turn_closed);
    assert!(assembly.is_empty());
    assert_eq!(
        store.agent_message_snapshot(id).await.unwrap(),
        Some(advanced)
    );
    assert_eq!(store.agent_log(id, 0, 200).await.unwrap(), logs);
    assert_original_turn_reply(&logs, turn);
}

#[tokio::test]
async fn prepublication_retry_cannot_apply_to_a_successor_turn() {
    let (store, working, healthy) = working_agent().await;
    let id = &working.id;
    let original_turn = working.conversation.active_turn.unwrap();
    let mut assembly = stage_reply(&healthy, id).await;
    let recorder = DurableAgentUpdateRecorder::new(Arc::new(LostCommitReply {
        store: store.clone(),
        fail_next: AtomicBool::new(false),
        publication_error: std::sync::Mutex::new(Some(prepublication_failure())),
        advance_on_read: AtomicBool::new(false),
        publish_on_commit: AtomicBool::new(false),
    }));
    let terminal = retained(2, Some(identity_terminal(&working)));
    assert!(matches!(
        recorder
            .record_output(id, 1, &mut assembly, &terminal, NOW.into())
            .await,
        Err(AgentConversationError::Unavailable(detail)) if detail.contains("preflight failure")
    ));
    // Close the original turn independently, without committing the failed receipt.
    healthy
        .record_update(
            id,
            1,
            &mut AgentMessageAssembly::default(),
            &turn_ended(),
            NOW.into(),
        )
        .await
        .unwrap();
    let ready = store.get_agent(id).await.unwrap().unwrap();
    store
        .commit_agent_conversation(begin_turn(&store, ready))
        .await
        .unwrap();
    let before = store.agent_message_snapshot(id).await.unwrap().unwrap();
    assert!(before.agent.conversation.active_turn.unwrap() > original_turn);
    let logs = store.agent_log(id, 0, 200).await.unwrap();

    assert!(matches!(
        recorder
            .record_output(id, 1, &mut assembly, &terminal, NOW.into())
            .await,
        Err(AgentConversationError::InvalidState(_))
    ));
    assert_eq!(
        store.agent_message_snapshot(id).await.unwrap(),
        Some(before)
    );
    assert_eq!(store.agent_log(id, 0, 200).await.unwrap(), logs);
    assert_original_turn_reply(&logs, original_turn);
}

#[tokio::test]
async fn prepublication_retry_cannot_apply_after_generation_replacement() {
    let (store, working, healthy) = working_agent().await;
    let id = &working.id;
    let mut assembly = stage_reply(&healthy, id).await;
    let recorder = DurableAgentUpdateRecorder::new(Arc::new(LostCommitReply {
        store: store.clone(),
        fail_next: AtomicBool::new(false),
        publication_error: std::sync::Mutex::new(Some(prepublication_failure())),
        advance_on_read: AtomicBool::new(false),
        publish_on_commit: AtomicBool::new(false),
    }));
    let terminal = retained(2, Some(identity_terminal(&working)));
    assert!(matches!(
        recorder
            .record_output(id, 1, &mut assembly, &terminal, NOW.into())
            .await,
        Err(AgentConversationError::Unavailable(detail)) if detail.contains("preflight failure")
    ));
    // Change the runtime generation with the original active turn still visible.
    let mut replacement = working.clone();
    replacement.conversation.runtime_generation = Some(2);
    store.seed_turn_policy_fixture(replacement);
    let before = store.agent_message_snapshot(id).await.unwrap();
    let logs = store.agent_log(id, 0, 200).await.unwrap();

    assert_eq!(
        recorder
            .record_output(id, 1, &mut assembly, &terminal, NOW.into())
            .await,
        Err(AgentConversationError::StaleGeneration)
    );
    assert_eq!(store.agent_message_snapshot(id).await.unwrap(), before);
    assert_eq!(store.agent_log(id, 0, 200).await.unwrap(), logs);
}

#[tokio::test]
async fn prepublication_failure_preserves_an_earlier_ambiguous_anchor() {
    let (store, working, healthy) = working_agent().await;
    let id = &working.id;
    let mut assembly = stage_reply(&healthy, id).await;
    let fault = Arc::new(LostCommitReply {
        store: store.clone(),
        fail_next: AtomicBool::new(false),
        publication_error: std::sync::Mutex::new(Some(SandboxStoreError::Unavailable(
            "simulated unresolved commit".into(),
        ))),
        advance_on_read: AtomicBool::new(false),
        publish_on_commit: AtomicBool::new(false),
    });
    let recorder = DurableAgentUpdateRecorder::new(fault.clone());
    let terminal = retained(2, Some(identity_terminal(&working)));
    assert!(matches!(
        recorder
            .record_output(id, 1, &mut assembly, &terminal, NOW.into())
            .await,
        Err(AgentConversationError::Unavailable(detail)) if detail.contains("unresolved commit")
    ));
    *fault.publication_error.lock().unwrap() = Some(prepublication_failure());
    assert!(matches!(
        recorder
            .record_output(id, 1, &mut assembly, &terminal, NOW.into())
            .await,
        Err(AgentConversationError::Unavailable(detail)) if detail.contains("preflight failure")
    ));
    anchor_tests::publish_connection(&store, id).await;
    let advanced = store.agent_message_snapshot(id).await.unwrap();
    let logs = store.agent_log(id, 0, 200).await.unwrap();

    assert!(matches!(
        recorder.record_output(id, 1, &mut assembly, &terminal, NOW.into()).await,
        Err(AgentConversationError::InvalidState(detail))
            if detail.contains("no longer the current checkpoint")
    ));
    assert_eq!(store.agent_message_snapshot(id).await.unwrap(), advanced);
    assert_eq!(store.agent_log(id, 0, 200).await.unwrap(), logs);

    // The old observer must leave its journal receipt unacknowledged.
    // Resume from the durable cursor, exactly as a replacement observer does.
    let mut resumed = AgentMessageAssembly::default();
    recorder
        .restore_assembly(id, 1, &mut resumed)
        .await
        .unwrap();
    for _ in 0..2 {
        let result = recorder
            .record_output(id, 1, &mut resumed, &terminal, NOW.into())
            .await
            .unwrap();
        assert_eq!(
            result.committed.as_ref().map(|source| source.cursor),
            Some(2)
        );
    }
    assert_original_turn_reply(
        &store.agent_log(id, 0, 200).await.unwrap(),
        working.conversation.active_turn.unwrap(),
    );
}

fn idle_commands_update(cursor: u64) -> ConversationUpdate {
    retained(
        cursor,
        Some(ConversationUpdate::Said(
            layer3_adapter::SessionUpdate::AvailableCommandsUpdate(
                layer3_adapter::AvailableCommandsUpdate::new(vec![
                    layer3_adapter::AvailableCommand::new("review", "Review the worktree"),
                ]),
            ),
        )),
    )
}

fn assert_single_commands_entry(logs: &[AgentLogEntry]) {
    let entries: Vec<_> = logs
        .iter()
        .filter(|entry| matches!(entry.kind, AgentLogKind::AvailableCommandsSet { .. }))
        .collect();
    assert_eq!(
        entries.len(),
        1,
        "expected one commands update: {entries:?}"
    );
    assert_eq!(
        entries[0].kind,
        AgentLogKind::AvailableCommandsSet {
            commands: vec![crate::sandbox::AgentAvailableCommand {
                name: "review".into(),
                description: "Review the worktree".into(),
            }],
        }
    );
}

struct BeginTurnOnFirstCommit {
    store: crate::sandbox::store::InMemorySandboxStore,
    begin_turn_next: AtomicBool,
    commit_calls: std::sync::atomic::AtomicUsize,
}

#[async_trait::async_trait]
impl AgentLogStore for BeginTurnOnFirstCommit {
    async fn append_agent_log(
        &self,
        id: &AgentId,
        at: String,
        kind: AgentLogKind,
    ) -> Result<AgentLogEntry, SandboxStoreError> {
        self.store.append_agent_log(id, at, kind).await
    }

    async fn agent_log(
        &self,
        id: &AgentId,
        after: u64,
        limit: u16,
    ) -> Result<Vec<AgentLogEntry>, SandboxStoreError> {
        self.store.agent_log(id, after, limit).await
    }
}

#[async_trait::async_trait]
impl AgentStore for BeginTurnOnFirstCommit {
    async fn create_agent(&self, agent: Agent) -> Result<(), SandboxStoreError> {
        self.store.create_agent(agent).await
    }
    async fn get_agent(&self, id: &AgentId) -> Result<Option<Agent>, SandboxStoreError> {
        self.store.get_agent(id).await
    }
    async fn save_agent(&self, revision: u64, agent: Agent) -> Result<(), SandboxStoreError> {
        self.store.save_agent(revision, agent).await
    }
    async fn list_agents(
        &self,
        owner: &SubjectId,
        page: &PageRequest,
    ) -> Result<Page<Agent>, SandboxStoreError> {
        self.store.list_agents(owner, page).await
    }
}

#[async_trait::async_trait]
impl AgentConversationStore for BeginTurnOnFirstCommit {
    async fn agent_message_snapshot(
        &self,
        id: &AgentId,
    ) -> Result<Option<crate::sandbox::store::AgentMessageSnapshot>, SandboxStoreError> {
        self.store.agent_message_snapshot(id).await
    }

    async fn agent_message_checkpoint(
        &self,
        id: &AgentId,
    ) -> Result<Option<AgentMessageCheckpoint>, SandboxStoreError> {
        self.store.agent_message_checkpoint(id).await
    }

    async fn commit_agent_message_update(
        &self,
        current: Agent,
        previous: Option<AgentMessageCheckpoint>,
        next: AgentMessageCheckpoint,
        mutation: Option<AgentConversationMutation>,
    ) -> Result<AgentUpdateOutcome, SandboxStoreError> {
        self.commit_calls.fetch_add(1, Ordering::SeqCst);
        if self.begin_turn_next.swap(false, Ordering::SeqCst) {
            self.store
                .commit_agent_conversation(begin_turn(&self.store, current.clone()))
                .await?;
            let conflict = self
                .store
                .commit_agent_message_update(current, previous, next, mutation)
                .await;
            assert_eq!(conflict, Err(SandboxStoreError::Conflict));
            return conflict;
        }
        self.store
            .commit_agent_message_update(current, previous, next, mutation)
            .await
    }

    async fn commit_agent_conversation(
        &self,
        mutation: AgentConversationMutation,
    ) -> Result<Vec<AgentLogEntry>, SandboxStoreError> {
        self.store.commit_agent_conversation(mutation).await
    }

    async fn pending_agent_approvals(
        &self,
        id: &AgentId,
    ) -> Result<Vec<AgentLogEntry>, SandboxStoreError> {
        self.store.pending_agent_approvals(id).await
    }
}

#[tokio::test]
async fn idle_update_retries_cleanly_after_conflict_with_concurrent_turn_start() {
    let (store, ready) = ready_agent(None).await;
    assert_eq!(ready.status, AgentStatus::Ready);
    assert_eq!(ready.conversation.active_turn, None);
    let expected_turn = ready.conversation.last_seq + 1;
    let racing = Arc::new(BeginTurnOnFirstCommit {
        store: store.clone(),
        begin_turn_next: AtomicBool::new(true),
        commit_calls: std::sync::atomic::AtomicUsize::new(0),
    });
    let recorder = DurableAgentUpdateRecorder::new(racing.clone());
    let mut assembly = AgentMessageAssembly::default();
    let update = idle_commands_update(1);
    let ConversationUpdate::RuntimeOutput { receipt, .. } = &update else {
        unreachable!("retained idle update must carry a receipt");
    };

    let commit = recorder
        .record_output(&ready.id, 1, &mut assembly, &update, NOW.into())
        .await
        .expect("uncommitted Conflict during idle update must retry cleanly after turn start");
    assert_eq!(racing.commit_calls.load(Ordering::SeqCst), 2);
    assert_eq!(commit.committed.as_ref(), Some(&receipt.source));
    assert!(!commit.outcome.turn_closed);
    assert!(assembly.pending_update.is_none());

    let committed = store
        .agent_message_snapshot(&ready.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(committed.agent.status, AgentStatus::Working);
    assert_eq!(
        committed.agent.conversation.active_turn,
        Some(expected_turn)
    );
    assert_eq!(
        committed.checkpoint.as_ref().unwrap().output.as_ref(),
        Some(&receipt.source)
    );
    let logs = store.agent_log(&ready.id, 0, 200).await.unwrap();
    assert!(logs.iter().any(|entry| {
        entry.seq == expected_turn
            && matches!(
                entry.kind,
                AgentLogKind::TurnStarted { turn_sequence, .. } if turn_sequence == expected_turn
            )
    }));
    assert_single_commands_entry(&logs);
}

#[tokio::test]
async fn idle_prepublication_retry_succeeds_after_turn_starts() {
    let (store, ready) = ready_agent(None).await;
    assert_eq!(ready.status, AgentStatus::Ready);
    assert_eq!(ready.conversation.active_turn, None);
    let before = store.agent_message_snapshot(&ready.id).await.unwrap();
    let before_logs = store.agent_log(&ready.id, 0, 200).await.unwrap();
    let recorder = DurableAgentUpdateRecorder::new(Arc::new(LostCommitReply {
        store: store.clone(),
        fail_next: AtomicBool::new(false),
        publication_error: std::sync::Mutex::new(Some(prepublication_failure())),
        advance_on_read: AtomicBool::new(false),
        publish_on_commit: AtomicBool::new(false),
    }));
    let mut assembly = AgentMessageAssembly::default();
    let update = idle_commands_update(1);
    let ConversationUpdate::RuntimeOutput { receipt, .. } = &update else {
        unreachable!("retained idle update must carry a receipt");
    };

    assert!(matches!(
        recorder
            .record_output(&ready.id, 1, &mut assembly, &update, NOW.into())
            .await,
        Err(AgentConversationError::Unavailable(detail)) if detail.contains("preflight failure")
    ));
    assert_eq!(
        assembly
            .pending_update
            .as_ref()
            .map(|pending| pending.active_turn),
        Some(None)
    );
    assert_eq!(
        store.agent_message_snapshot(&ready.id).await.unwrap(),
        before
    );
    assert_eq!(
        store.agent_log(&ready.id, 0, 200).await.unwrap(),
        before_logs
    );

    store
        .commit_agent_conversation(begin_turn(&store, ready.clone()))
        .await
        .unwrap();
    let working = store
        .agent_message_snapshot(&ready.id)
        .await
        .unwrap()
        .unwrap();
    let turn = working.agent.conversation.active_turn.unwrap();

    let recovered = recorder
        .record_output(&ready.id, 1, &mut assembly, &update, NOW.into())
        .await
        .expect("unpublished idle update must retry cleanly after active_turn starts");
    assert_eq!(recovered.committed.as_ref(), Some(&receipt.source));
    assert!(!recovered.outcome.turn_closed);
    assert!(assembly.pending_update.is_none());

    let committed = store
        .agent_message_snapshot(&ready.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(committed.agent.status, AgentStatus::Working);
    assert_eq!(committed.agent.conversation.active_turn, Some(turn));
    assert_eq!(
        committed.checkpoint.as_ref().unwrap().output.as_ref(),
        Some(&receipt.source)
    );
    assert_single_commands_entry(&store.agent_log(&ready.id, 0, 200).await.unwrap());
}

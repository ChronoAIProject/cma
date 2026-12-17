use super::*;
use layer2_core::sandbox::{
    AgentRestartControl, AgentRestartObservation, AgentRestartService, AgentServiceError,
    FirstMessageDelivery, FirstMessageRecord,
};
use std::sync::atomic::{AtomicUsize, Ordering};

struct ClosedProcess {
    source: AgentRestartSource,
    observations: AtomicUsize,
}

pub(in crate::store::sandbox_mongo_integration_tests) fn restart_with_close_proof(
    store: Arc<MongoSandboxStore>,
    source: AgentRestartSource,
) -> Arc<AgentRestartService> {
    AgentRestartService::new(
        store,
        Arc::new(ClosedProcess {
            source,
            observations: AtomicUsize::new(0),
        }),
    )
}

#[async_trait::async_trait]
impl AgentRestartObservation for ClosedProcess {
    async fn prove_closed(
        &self,
        _agent: &Agent,
        _sandbox: &layer2_core::sandbox::Sandbox,
        _workspace: &layer2_core::sandbox::Workspace,
        _worktree: &layer2_core::sandbox::Worktree,
    ) -> Result<AgentRestartSource, AgentServiceError> {
        self.observations.fetch_add(1, Ordering::SeqCst);
        Ok(self.source.clone())
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn owner_stop_first_message_restart_repairs_exact_history() {
    for segmented in [false, true] {
        for case in [
            FirstMessageHistory::Working,
            FirstMessageHistory::Interrupted,
            FirstMessageHistory::LaterTurn,
        ] {
            check_repair(segmented, case).await;
        }
    }
}

#[derive(Clone, Copy)]
enum FirstMessageHistory {
    Working,
    Interrupted,
    LaterTurn,
}

async fn check_repair(segmented: bool, case: FirstMessageHistory) {
    let (client, name) = database("restart_first_message").await;
    crate::store::MongoOperationStore::open_for_test(&client, &name)
        .await
        .unwrap();
    let store = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
    let ready = ready_conversation_fixture(&store, "restart-admission").await;
    let (mut seeded, historical_source) = if matches!(case, FirstMessageHistory::Working) {
        (ready, None)
    } else {
        let (stopped, source) = stop_fixture(&store, ready).await;
        (stopped, Some(source))
    };
    // Keep the full numbered startup prefix, including its Ready transition.
    let startup_tail = seeded.conversation.last_seq;
    let first_turn_sequence = startup_tail + 1;
    let mut first = FirstMessageRecord::new(&seeded.creation_key, "first prompt", NOW).unwrap();
    first
        .fence_dispatch_for(first_turn_sequence, first_turn_sequence, 1, NOW.into())
        .unwrap();
    first.mark_write_confirmed(NOW.into()).unwrap();
    seeded.conversation.first_message = Some(first);
    let mut log = vec![
        AgentLogKind::TurnStarted {
            turn_sequence: first_turn_sequence,
            origin_key: None,
            model: None,
        },
        AgentLogKind::OwnerMessage {
            content: "first prompt".into(),
        },
        AgentLogKind::FirstMessageChanged {
            state: FirstMessageDelivery::WriteConfirmed,
            recovery_generation: 0,
        },
    ];
    if matches!(case, FirstMessageHistory::Working) {
        seeded.status = AgentStatus::Working;
        seeded.conversation.active_turn = Some(first_turn_sequence);
    } else {
        log.push(AgentLogKind::TurnInterrupted {
            turn_sequence: first_turn_sequence,
        });
    }
    if matches!(case, FirstMessageHistory::LaterTurn) {
        let later_turn_sequence = first_turn_sequence + log.len() as u64;
        log.extend([
            AgentLogKind::TurnStarted {
                turn_sequence: later_turn_sequence,
                origin_key: None,
                model: None,
            },
            AgentLogKind::OwnerMessage {
                content: "later prompt".into(),
            },
            AgentLogKind::TurnInterrupted {
                turn_sequence: later_turn_sequence,
            },
        ]);
    }
    seeded.conversation.last_seq = startup_tail + log.len() as u64;
    store
        .agent_log
        .insert_many(log.into_iter().enumerate().map(|(index, kind)| {
            crate::store::agent_log::log_document(&AgentLogEntry {
                agent_id: seeded.id.clone(),
                seq: first_turn_sequence + index as u64,
                appended_at: NOW.into(),
                kind,
            })
            .unwrap()
        }))
        .await
        .unwrap();
    replace_agent_fixture(&store, &seeded).await;
    store
        .agents
        .update_one(
            doc! {"_id": seeded.id.as_str()},
            doc! {
                "$set": {"last_seq": i64::try_from(seeded.conversation.last_seq).unwrap()},
                "$unset": {crate::store::agent_log_integrity::INTEGRITY_FIELD: ""},
            },
        )
        .await
        .unwrap();
    let seeded = store.get_agent(&seeded.id).await.unwrap().unwrap();
    let (stopped, source) = if let Some(source) = historical_source {
        (seeded, source)
    } else {
        let before_stop = seeded.conversation.last_seq;
        let (stopped, source) = stop_fixture(&store, seeded).await;
        let settlement = store.agent_log(&stopped.id, before_stop, 10).await.unwrap();
        assert!(matches!(
            settlement.as_slice(),
            [
                AgentLogEntry { seq: interruption, kind: AgentLogKind::TurnInterrupted { turn_sequence }, .. },
                AgentLogEntry {
                    seq: failure,
                    kind: AgentLogKind::FirstMessageChanged { state: FirstMessageDelivery::Failed, .. },
                    ..
                },
            ] if *turn_sequence == first_turn_sequence && *interruption == before_stop + 1
                && *failure == before_stop + 2
        ));
        (stopped, source)
    };
    let stop = AgentLogKind::Stopped {
        reason: AgentStopReason::Owner.as_str().into(),
    };
    if segmented {
        cancellation::adopt_with_entry(&client, &name, &store, &stopped, stop, MINUTE.into()).await;
    } else {
        store
            .append_agent_log(&stopped.id, MINUTE.into(), stop)
            .await
            .unwrap();
    }
    let stopped = store.get_agent(&stopped.id).await.unwrap().unwrap();
    let history = store.agent_log(&stopped.id, 0, 20).await.unwrap();
    let caller = request(&stopped, &source, "test-owner-restart", [1; 32]).caller;
    let proof = Arc::new(ClosedProcess {
        source,
        observations: AtomicUsize::new(0),
    });
    let restart = AgentRestartService::new(store.clone(), proof.clone());
    let result = restart.restart(&caller, &stopped.id, "owner-restart").await;
    if matches!(case, FirstMessageHistory::LaterTurn) {
        assert_eq!(result, Err(AgentServiceError::RestartTurnUnsettled));
        assert_eq!(
            store.get_agent(&stopped.id).await.unwrap().as_ref(),
            Some(&stopped)
        );
        assert_eq!(store.agent_log(&stopped.id, 0, 20).await.unwrap(), history);
    } else {
        let accepted = result.unwrap();
        let published = store.agent_log(&stopped.id, 0, 20).await.unwrap();
        if matches!(case, FirstMessageHistory::Interrupted) {
            let appended = published.strip_prefix(history.as_slice()).unwrap();
            assert!(matches!(
                appended,
                [AgentLogEntry {
                    seq,
                    kind: AgentLogKind::FirstMessageChanged {
                        state: FirstMessageDelivery::Failed,
                        ..
                    },
                    ..
                }] if *seq == stopped.conversation.last_seq + 1
            ));
        } else {
            assert_eq!(published, history);
        }
        assert_eq!(
            restart
                .restart(&caller, &stopped.id, "owner-restart")
                .await
                .unwrap(),
            accepted
        );
        let now = store.get_agent(&stopped.id).await.unwrap().unwrap();
        assert_eq!(now.status, AgentStatus::Restarting);
        assert!(now.conversation.active_turn.is_none());
        let first = now.conversation.first_message.unwrap();
        assert_eq!(first.state, FirstMessageDelivery::Failed);
        assert_eq!(first.turn_sequence, Some(first_turn_sequence));
        assert_eq!(first.write_confirmed_at.as_deref(), Some(NOW));
        assert_eq!(
            store.agent_log(&stopped.id, 0, 20).await.unwrap(),
            published
        );
    }
    assert_eq!(proof.observations.load(Ordering::SeqCst), 1);
    client.database(&name).drop().await.unwrap();
}

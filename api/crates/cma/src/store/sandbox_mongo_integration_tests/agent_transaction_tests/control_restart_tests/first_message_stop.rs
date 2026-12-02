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
        check_repair(segmented, false).await;
        check_repair(segmented, true).await;
    }
}

async fn check_repair(segmented: bool, stale: bool) {
    let (client, name) = database("restart_first_message").await;
    crate::store::MongoOperationStore::open_for_test(&client, &name)
        .await
        .unwrap();
    let store = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
    let (mut stopped, source) = stopped_agent(&store).await;
    // Keep the full numbered startup prefix, including its Ready transition.
    let startup_tail = stopped.conversation.last_seq;
    let first_turn_sequence = startup_tail + 1;
    let mut first = FirstMessageRecord::new(&stopped.creation_key, "first prompt", NOW).unwrap();
    first
        .fence_dispatch_for(first_turn_sequence, first_turn_sequence, 1, NOW.into())
        .unwrap();
    first.mark_write_confirmed(NOW.into()).unwrap();
    stopped.conversation.first_message = Some(first);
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
        AgentLogKind::TurnInterrupted {
            turn_sequence: first_turn_sequence,
        },
    ];
    if stale {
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
    let stop = AgentLogKind::Stopped {
        reason: "owner".into(),
    };
    stopped.conversation.last_seq = startup_tail + log.len() as u64;
    store
        .agent_log
        .insert_many(log.into_iter().enumerate().map(|(index, kind)| {
            crate::store::agent_log::log_document(&AgentLogEntry {
                agent_id: stopped.id.clone(),
                seq: first_turn_sequence + index as u64,
                appended_at: MINUTE.into(),
                kind,
            })
            .unwrap()
        }))
        .await
        .unwrap();
    replace_agent_fixture(&store, &stopped).await;
    store
        .agents
        .update_one(
            doc! {"_id": stopped.id.as_str()},
            doc! {
                "$set": {"last_seq": i64::try_from(stopped.conversation.last_seq).unwrap()},
                "$unset": {crate::store::agent_log_integrity::INTEGRITY_FIELD: ""},
            },
        )
        .await
        .unwrap();
    // The standard fixture uses placeholder early rows. Restore the retained
    // start and native conversation events for both formats before proof.
    if segmented {
        cancellation::adopt_with_entry(&client, &name, &store, &stopped, stop, MINUTE.into()).await;
        stopped = store.get_agent(&stopped.id).await.unwrap().unwrap();
    } else {
        for (seq, kind) in [
            (
                1,
                AgentLogKind::Created {
                    workspace_id: stopped.workspace_id.clone(),
                    worktree_id: stopped.worktree_id.clone(),
                },
            ),
            (
                2,
                AgentLogKind::ConversationOpened {
                    conversation_id: stopped.conversation.conversation_id.clone().unwrap(),
                    runtime_generation: stopped.conversation.runtime_generation.unwrap(),
                },
            ),
        ] {
            store
                .agent_log
                .replace_one(
                    doc! {"agent_id": stopped.id.as_str(), "seq": seq as i64},
                    crate::store::agent_log::log_document(&AgentLogEntry {
                        agent_id: stopped.id.clone(),
                        seq,
                        appended_at: NOW.into(),
                        kind,
                    })
                    .unwrap(),
                )
                .await
                .unwrap();
        }
        store
            .append_agent_log(&stopped.id, MINUTE.into(), stop)
            .await
            .unwrap();
        stopped = store.get_agent(&stopped.id).await.unwrap().unwrap();
    }
    let caller = request(&stopped, &source, "test-owner-restart", [1; 32]).caller;
    let proof = Arc::new(ClosedProcess {
        source,
        observations: AtomicUsize::new(0),
    });
    let restart = AgentRestartService::new(store.clone(), proof.clone());
    let result = restart.restart(&caller, &stopped.id, "owner-restart").await;
    if !stale {
        let accepted = result.unwrap();
        assert_eq!(
            restart
                .restart(&caller, &stopped.id, "owner-restart")
                .await
                .unwrap(),
            accepted
        );
        let now = store.get_agent(&stopped.id).await.unwrap().unwrap();
        assert_eq!(now.status, AgentStatus::Restarting);
        let first = now.conversation.first_message.unwrap();
        assert_eq!(first.state, FirstMessageDelivery::Failed);
        assert_eq!(first.turn_sequence, Some(first_turn_sequence));
        assert_eq!(first.write_confirmed_at.as_deref(), Some(NOW));
        let stopped_at_sequence = stopped.conversation.last_seq;
        let appended = store
            .agent_log(&stopped.id, stopped_at_sequence, 10)
            .await
            .unwrap();
        assert!(matches!(
            appended.as_slice(),
            [AgentLogEntry {
                seq,
                kind: AgentLogKind::FirstMessageChanged {
                    state: FirstMessageDelivery::Failed,
                    ..
                },
                ..
            }] if *seq == stopped_at_sequence + 1
        ));
        assert_eq!(proof.observations.load(Ordering::SeqCst), 1);
    } else {
        assert!(result.is_err());
        assert_eq!(store.get_agent(&stopped.id).await.unwrap(), Some(stopped));
        assert_eq!(proof.observations.load(Ordering::SeqCst), 1);
    }
    client.database(&name).drop().await.unwrap();
}

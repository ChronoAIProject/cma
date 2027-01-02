use super::*;
use crate::store::agent_log_integrity::{
    audit_checkpoint, integrity_document, scan_complete_log_with_session, INTEGRITY_FIELD,
};
use crate::store::agent_log_telemetry::ScanCaller;
use crate::store::sandbox_mongo_integration_tests::{
    agent_transaction_tests::control_restart_tests::{
        first_message_stop::restart_with_close_proof, stop_fixture_at,
    },
    replace_agent_fixture,
};
use layer2_core::sandbox::{
    AgentEffect, AgentLogKind, AgentOperationDelivery, AgentOperationFailure, AgentRestartControl,
    AgentStopReason, AgentWorkReceipt,
};
use layer3_adapter::AgentProcessAction;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PriorOutcome {
    InProgress,
    Cancelled,
    Completed,
    RuntimeLost,
    RuntimeLostWrongDelivery,
    RuntimeLostWrongCause,
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn owner_stop_first_message_common_bound_outcomes() {
    use PriorOutcome::*;
    for historical in [false, true] {
        for prior in [
            InProgress,
            Cancelled,
            Completed,
            RuntimeLost,
            RuntimeLostWrongDelivery,
            RuntimeLostWrongCause,
        ] {
            Box::pin(check_owner_interruption(historical, prior)).await;
        }
    }
}

async fn check_owner_interruption(historical: bool, prior: PriorOutcome) {
    use PriorOutcome::*;
    let runtime_lost = matches!(
        prior,
        RuntimeLost | RuntimeLostWrongDelivery | RuntimeLostWrongCause
    );
    let accepted = matches!(prior, InProgress | Cancelled | RuntimeLost);
    let f = Fixture::new(FirstMessagePurpose::Setup, false, runtime_lost).await;
    let id = &f.source.receipt.envelope.command_id;
    if runtime_lost {
        record_runtime_loss(&f).await;
    } else {
        f.start(&mut AgentMessageAssembly::default()).await;
    }
    let mut current = f.store.get_agent(&f.agent.id).await.unwrap().unwrap();
    assert!(current.conversation.active_turn.is_some());
    assert_eq!(current.status, AgentStatus::Working);
    current.work.receipts.push(AgentWorkReceipt {
        effect: AgentEffect::OpenConversation,
        operation_id: AgentProcessAction::Open.operation_id(current.id.as_str(), 1),
        request_sha256: "a".repeat(64),
        completed_at: f.agent.ready_at.clone().unwrap(),
    });
    replace_agent_fixture(&f.store, &current).await;
    let mut command = f.store.get_command(id).await.unwrap().unwrap();
    assert_eq!(
        command.status,
        if runtime_lost {
            AgentResponseStatus::Failed
        } else {
            AgentResponseStatus::InProgress
        }
    );
    let at = layer2_core::now_rfc3339();
    let history = if historical {
        Some(historical_owner_stop(&f, &current, &at).await)
    } else {
        None
    };
    let edited = matches!(
        prior,
        Cancelled | Completed | RuntimeLostWrongDelivery | RuntimeLostWrongCause
    );
    if edited {
        match prior {
            Cancelled => command.status = AgentResponseStatus::Cancelled,
            Completed => command.status = AgentResponseStatus::Completed,
            RuntimeLostWrongDelivery => {
                command.work.observation.as_mut().unwrap().delivery =
                    AgentOperationDelivery::WriteConfirmed;
            }
            RuntimeLostWrongCause => {
                // Preserve the code but contradict the durable causal event.
                command.work.failure.as_mut().unwrap().at =
                    layer2_core::rfc3339_at(SystemTime::now() + Duration::from_secs(60));
            }
            _ => unreachable!(),
        }
        command.work.lease = None;
        command.revision += 1;
        f.store
            .agent_command_orders
            .update_one(
                doc! {"_id":current.id.as_str()},
                doc! {"$unset":{"lease":""}},
            )
            .await
            .unwrap();
    }
    if historical || edited {
        f.store
            .agent_commands
            .replace_one(
                doc! {"_id":id.as_str()},
                crate::store::agent_commands::command_document(&command).unwrap(),
            )
            .await
            .unwrap();
    }
    let before = if let Some((stopped, source)) = history {
        let mut session = f.client.start_session().await.unwrap();
        let mut entries = Vec::new();
        let summary = scan_complete_log_with_session(
            ScanCaller::CommandReconciliation,
            &f.store,
            &stopped.id,
            stopped.conversation.last_seq,
            &mut session,
            |entry| {
                entries.push(entry);
                Ok(())
            },
        )
        .await
        .unwrap();
        let semantic = audit_checkpoint(f.store.logs(), &stopped, &entries, &mut session)
            .await
            .unwrap();
        assert!(semantic.valid);
        f.store.agents.update_one(
            doc! {"_id":stopped.id.as_str()},
            doc! {"$set":{INTEGRITY_FIELD:integrity_document(&stopped, &summary, stopped.revision, semantic).unwrap()}},
        ).await.unwrap();
        let restart = restart_with_close_proof(f.store.clone(), source);
        let result = restart
            .restart(
                &f.owner.caller,
                &stopped.id,
                "historical-common-owner-restart",
            )
            .await;
        assert_eq!(result.is_ok(), accepted, "historical {prior:?}: {result:?}");
        if !accepted {
            assert_eq!(
                result.unwrap_err(),
                layer2_core::sandbox::AgentServiceError::RestartTurnUnsettled
            );
        }
        stopped
    } else {
        // Stop seals the turn and settles its command when it is admitted.
        // A generic worker publication cannot close a live runtime.
        let result = f
            .store
            .schedule_agent_stop(AgentStopRequest {
                target: AgentControlTarget::from(&current),
                reason: AgentStopReason::Owner,
                requested_at: at,
            })
            .await;
        assert_eq!(result.is_ok(), accepted, "admission {prior:?}: {result:?}");
        if let Ok(stopping) = result {
            assert_eq!(stopping.agent().status, AgentStatus::Stopping);
            assert!(stopping.agent().conversation.active_turn.is_none());
        }
        current
    };
    let after = f.store.get_agent(&before.id).await.unwrap().unwrap();
    let recorded = f.store.get_command(id).await.unwrap().unwrap();
    if !accepted {
        assert_eq!(after, before);
        assert_eq!(recorded, command);
    } else {
        if prior == InProgress {
            assert_eq!(recorded.status, AgentResponseStatus::Cancelled);
        } else {
            assert_eq!(recorded, command);
        }
        assert_eq!(recorded.receipt, command.receipt);
        assert_eq!(recorded.work.dispatch, command.work.dispatch);
        assert_eq!(
            after.conversation.first_message.unwrap().state,
            FirstMessageDelivery::Failed
        );
    }
    f.close().await;
}

// Capture the fenced close with a coherent receipt before installing the
// historical command variant. Older Stops interrupted the Turn and recorded
// Stopped while leaving first-message settlement to Restart.
async fn historical_owner_stop(
    f: &Fixture,
    current: &Agent,
    at: &str,
) -> (Agent, layer2_core::sandbox::store::AgentRestartSource) {
    crate::store::MongoOperationStore::open_for_test(&f.client, &f.database)
        .await
        .unwrap();
    let lane_key = doc! {"_id": current.id.as_str()};
    let lane = f
        .store
        .agent_command_orders
        .find_one(lane_key.clone())
        .await
        .unwrap()
        .unwrap();
    let (mut stopped, source) = stop_fixture_at(&f.store, current.clone(), at, at).await;
    let head = i64::try_from(stopped.conversation.last_seq).unwrap();
    let changed = f
        .store
        .agent_log
        .update_one(
            doc! {"agent_id": stopped.id.as_str(), "seq": head,
            "record.kind.type": "first_message_changed", "record.kind.state": "failed"},
            doc! {"$set": {"record.kind": {"type": "stopped", "reason": "owner"}}},
        )
        .await
        .unwrap();
    assert_eq!(changed.modified_count, 1);
    stopped
        .conversation
        .first_message
        .clone_from(&current.conversation.first_message);
    assert_eq!(
        stopped.owner_restart_first_message_turn(),
        current.conversation.active_turn
    );
    // The modern checkpoint hashes the replaced final event. The full audit
    // below builds the historical checkpoint from the retained rows.
    let restored_agent = f
        .store
        .agents
        .update_one(
            doc! {"_id": stopped.id.as_str(), "revision": i64::try_from(stopped.revision).unwrap()},
            doc! {"$set": crate::store::agents::agent_replacement_fields(&stopped).unwrap(),
            "$unset": {(INTEGRITY_FIELD): ""}},
        )
        .await
        .unwrap();
    assert_eq!(restored_agent.modified_count, 1);
    let restored = f
        .store
        .agent_command_orders
        .replace_one(lane_key, lane)
        .await
        .unwrap();
    assert_eq!(restored.matched_count, 1);
    (stopped, source)
}

async fn record_runtime_loss(f: &Fixture) {
    let id = &f.source.receipt.envelope.command_id;
    f.worker.run_one(id).await.unwrap();
    let command = f.store.get_command(id).await.unwrap().unwrap();
    let dispatch = command.work.dispatch.as_ref().unwrap();
    let at = layer2_core::now_rfc3339();
    f.store
        .append_agent_log(
            &f.agent.id,
            at.clone(),
            AgentLogKind::OperationDeliveryChanged {
                operation_sequence: dispatch.operation_sequence,
                operation: command.receipt.envelope.command.kind(),
                state: AgentOperationDelivery::RuntimeLost,
            },
        )
        .await
        .unwrap();
    let settled = f.store.reconcile_command(id).await.unwrap();
    assert_eq!(settled.status, AgentResponseStatus::Failed);
    assert_eq!(
        settled.work.failure.unwrap(),
        CommandFailure {
            code: CommandFailureCode::RuntimeLost,
            at: at.clone(),
        }
    );
    // The historical row retains the terminal operation and the stale first message.
    let mut agent = f.store.get_agent(&f.agent.id).await.unwrap().unwrap();
    let operation = agent.conversation.operation.as_mut().unwrap();
    assert_eq!(operation.sequence, dispatch.operation_sequence);
    operation
        .retire_lost_runtime(
            AgentOperationFailure::new("runtime_lost", "the native write became uncertain", at)
                .unwrap(),
        )
        .unwrap();
    replace_agent_fixture(&f.store, &agent).await;
}

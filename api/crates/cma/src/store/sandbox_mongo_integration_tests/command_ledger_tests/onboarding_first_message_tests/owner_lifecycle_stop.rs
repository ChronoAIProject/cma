use super::*;
use layer2_core::sandbox::AgentEffect;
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
use layer2_core::sandbox::store::{
    AgentControlStore, AgentControlTarget, AgentStopRequest, AgentWorkMutation,
    AgentWorkPublication, AgentWorkPublicationLineage, AgentWorkPublicationParents,
};
use layer2_core::sandbox::{
    AgentLogKind, AgentOperationDelivery, AgentOperationFailure, AgentRestartControl,
    AgentStopReason, AgentWorkReceipt, SandboxEventKind,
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
    let opened_at = layer2_core::now_rfc3339();
    let opened = AgentLogKind::ConversationOpened {
        conversation_id: f.agent.conversation.conversation_id.clone().unwrap(),
        runtime_generation: 1,
    };
    f.store
        .append_agent_log(&f.agent.id, opened_at.clone(), opened)
        .await
        .unwrap();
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
        completed_at: opened_at,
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
    if matches!(
        prior,
        Cancelled | Completed | RuntimeLostWrongDelivery | RuntimeLostWrongCause
    ) {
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
            .agent_commands
            .replace_one(
                doc! {"_id":id.as_str()},
                crate::store::agent_commands::command_document(&command).unwrap(),
            )
            .await
            .unwrap();
        f.store
            .agent_command_orders
            .update_one(
                doc! {"_id":current.id.as_str()},
                doc! {"$unset":{"lease":""}},
            )
            .await
            .unwrap();
    }
    let at = layer2_core::now_rfc3339();
    let before = if historical {
        crate::store::MongoOperationStore::open_for_test(&f.client, &f.database)
            .await
            .unwrap();
        let (stopped, source) = stop_fixture_at(&f.store, current, &at, &at).await;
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
        let semantic = audit_checkpoint(&f.store, &stopped, &entries, &mut session)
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
        stopped
    } else {
        let claimed = claim_protected_stop(&f.store, current, &at).await;
        let mut stopped = claimed.clone();
        let mut logs = stopped.settle_owner_stop(&at).unwrap();
        logs.push(AgentLogKind::Stopped {
            reason: "owner".into(),
        });
        let fence = claimed.work.lease.as_ref().unwrap().fence;
        stopped
            .work
            .advance("owner-stop", fence, AgentWorkStep::None, at.clone())
            .unwrap();
        stopped
            .transition(
                AgentStatus::Stopped,
                at.clone(),
                Some(AgentStopReason::Owner),
            )
            .unwrap();
        stopped.conversation.last_seq += logs.len() as u64;
        let sandbox = f
            .store
            .get_sandbox(&stopped.sandbox_id)
            .await
            .unwrap()
            .unwrap();
        let workspace = f
            .store
            .get_workspace(&stopped.workspace_id)
            .await
            .unwrap()
            .unwrap();
        let worktree = f
            .store
            .get_worktree(&stopped.worktree_id)
            .await
            .unwrap()
            .unwrap();
        let mutation = AgentWorkMutation {
            expected_agent_revision: claimed.revision,
            holder: "owner-stop".into(),
            fence,
            worktree: None,
            appended_at: at,
            sandbox_event: Some(SandboxEventKind::AgentStatusChanged {
                agent_id: stopped.id.clone(),
                from: AgentStatus::Working,
                to: AgentStatus::Stopped,
            }),
            agent: stopped,
            agent_logs: logs,
        };
        let result = f
            .store
            .try_publish_agent_work(
                mutation,
                AgentWorkPublicationParents {
                    sandbox_revision: sandbox.revision,
                    workspace_revision: workspace.revision,
                    worktree_revision: worktree.revision,
                    lineage: AgentWorkPublicationLineage::Authorized,
                },
            )
            .await;
        if accepted {
            assert_eq!(result.unwrap(), AgentWorkPublication::Published);
        } else {
            assert!(result.is_err(), "{prior:?} {result:?}");
        }
        claimed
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

async fn claim_protected_stop(store: &MongoSandboxStore, current: Agent, at: &str) -> Agent {
    let mut pending = store
        .schedule_agent_stop(AgentStopRequest {
            target: AgentControlTarget::from(&current),
            reason: AgentStopReason::Owner,
            requested_at: at.into(),
        })
        .await
        .unwrap()
        .into_agent();
    let close = pending.close_process_request().unwrap();
    pending.work.receipts.push(AgentWorkReceipt {
        effect: AgentEffect::CloseProcess,
        operation_id: close.operation_id,
        request_sha256: close.request_sha256,
        completed_at: at.into(),
    });
    pending
        .work
        .schedule(AgentWorkStep::PublishStopped, at.into());
    replace_agent_fixture(store, &pending).await;
    store
        .claim_agent_work(
            &pending.id,
            "owner-stop",
            at.into(),
            layer2_core::rfc3339_at(SystemTime::now() + Duration::from_secs(60)),
        )
        .await
        .unwrap()
        .unwrap()
}

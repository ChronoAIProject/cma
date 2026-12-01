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
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::store::{
    AgentRuntimeLineage, AgentStopReceipt, AgentWorkMutation, AgentWorkPublication,
    AgentWorkPublicationLineage, AgentWorkPublicationParents,
};
use layer2_core::sandbox::{
    AgentEffect, AgentLogKind, AgentOperationDelivery, AgentOperationFailure, AgentRestartControl,
    AgentStopReason, AgentWorkLease, AgentWorkReceipt, SandboxEventKind,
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
        let lease = claimed.operation_lease().unwrap();
        let fence = lease.op_fence;
        stopped.work.settle(at.clone());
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
                from: claimed.status,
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

async fn claim_protected_stop(store: &MongoSandboxStore, mut agent: Agent, at: &str) -> Agent {
    use crate::sandbox::agent_process_proof::DurableAgentControlReceipt;
    use crate::store::sandbox_mongo::record_bson;
    use layer3_adapter::wire::v4::{MutationProvenance, RuntimeIdentity, StopAgentReceipt};
    use layer3_adapter::wire::FencedReceipt;
    use layer3_adapter::AgentSlot;

    // Exercise terminal publication with an active retained turn. Current
    // Stop admission already seals that turn, so seed this retained predecessor.
    let expected_revision = agent.revision;
    let expected_fence = agent.operation_fence();
    agent
        .request_stop(AgentStopReason::Owner, at.into())
        .unwrap();
    let mut lease = ActiveOpLease::successor(
        agent.operation_lease(),
        format!("fixture-stop-{}", agent.id),
        MajorOpKind::StopAgent,
        "owner-stop".into(),
        mongodb::bson::DateTime::now().timestamp_millis(),
    )
    .unwrap();
    lease.op_fence = expected_fence.checked_add(1).unwrap();
    let expiry = SystemTime::now() + Duration::from_secs(60);
    lease.lease_until_ms = mongodb::bson::DateTime::from_system_time(expiry).timestamp_millis();
    agent.work.next_fence = lease.op_fence + 1;
    agent.work.lease = Some(AgentWorkLease {
        holder: lease.owner_member.clone(),
        fence: lease.op_fence,
        expires_at: layer2_core::rfc3339_at(expiry),
    });
    agent.hydrate_operation_lease(Some(lease.clone()));
    let close = agent.close_process_request().unwrap();
    agent.work.receipts.push(AgentWorkReceipt {
        effect: AgentEffect::CloseProcess,
        operation_id: close.operation_id,
        request_sha256: close.request_sha256,
        completed_at: at.into(),
    });

    let sandbox = store.get_sandbox(&agent.sandbox_id).await.unwrap().unwrap();
    let runtime = sandbox.runtime.as_ref().unwrap();
    let lineage = AgentRuntimeLineage {
        sandbox_id: sandbox.id.clone(),
        generation: runtime.provision_generation.unwrap(),
        home_identity: sandbox
            .lifecycle
            .home
            .as_ref()
            .unwrap()
            .attachment()
            .unwrap()
            .identity()
            .unwrap(),
        boot_id: runtime.boot_id.clone().unwrap(),
    };
    let acknowledgement = DurableAgentControlReceipt::Stop {
        provenance: MutationProvenance {
            originating_fence: lease.originating_fence(),
            runtime: RuntimeIdentity {
                sandbox_id: sandbox.id.to_string(),
                generation: lineage.generation,
                home_identity: lineage.home_identity.clone(),
                boot_id: lineage.boot_id.clone(),
            },
            workspace_id: Some(agent.workspace_id.to_string()),
        },
        response: FencedReceipt::new(
            lease.op_fence,
            StopAgentReceipt {
                rt_op_id: lease
                    .effect_keys(agent.id.as_str())
                    .supervisor_operation_key("stop_agent")
                    .to_string(),
                slot: AgentSlot::new(agent.id.as_str()),
                live_processes: 0,
            },
        ),
    };
    let stop = AgentStopReceipt {
        agent_id: agent.id.clone(),
        workspace_id: agent.workspace_id.clone(),
        runtime: lineage,
        operation_id: lease.op_id.clone(),
        originating_fence: lease.originating_fence(),
        completed_at: at.into(),
    };
    let mut fields = crate::store::agents::agent_replacement_fields(&agent).unwrap();
    fields.insert("op_lease", record_bson(&lease).unwrap());
    fields.insert(
        "owner_stop_acknowledgement",
        doc! {
            "stop": record_bson(&stop).unwrap(),
            "worktree_id": agent.worktree_id.as_str(),
            "conversation_id": agent.conversation.conversation_id.as_ref().unwrap(),
            "receipt": record_bson(&acknowledgement).unwrap(),
        },
    );
    let key = doc! {
        "_id": agent.id.as_str(),
        "revision": i64::try_from(expected_revision).unwrap(),
        "op_lease.op_fence": i64::try_from(expected_fence).unwrap(),
    };
    let written = store
        .agents
        .update_one(key, doc! {"$set": fields})
        .await
        .unwrap();
    assert_eq!(written.matched_count, 1);
    let current = store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(current, agent);
    assert!(store.has_owner_stop_receipt(&current).await.unwrap());
    current
}

use super::*;
use crate::store::agents::agent_document;
use layer2_core::sandbox::{
    binding::BindingCredentialCustody, AgentOperationFailure, AgentOperationIntent,
    AgentOperationRecord, AgentStatus, AgentStopReason, QueuedAgentMessage,
};
use serde_json::json;

const AT: &str = "2026-10-29T08:13:00Z";

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn mongo_reprovision_requires_settlement_of_retained_child_commands() {
    let (client, database, store, _, controller, data) = super::super::tests::fixture().await;
    let mut binding = data.binding.clone();
    binding.state = layer2_core::sandbox::binding::BindingState::Ready;
    let mut target =
        BindingConversation::new(&binding, "retained_conversation".into(), AT.into()).unwrap();
    target.state = BindingConversationState::Retired;
    store
        .bindings
        .conversations
        .insert_one(conversation_document(&target).unwrap())
        .await
        .unwrap();
    let target_id = target.agent_id.as_str();
    let target_projections = |status, retained| {
        (
            status,
            retained,
            Bson::from(target_id),
            Bson::from(target_id),
        )
    };
    let array_id = Bson::Array(vec![target_id.into()]);
    let unsettled = [
        "admitted",
        "pending_startup",
        "queued",
        "running",
        "in_progress",
        "waiting_action",
        "unknown",
    ]
    .into_iter()
    .map(|status| target_projections(Some(Bson::from(status)), Bson::from(status)))
    .chain([
        target_projections(None, "completed".into()),
        target_projections(Some("interrupted".into()), "running".into()),
        target_projections(Some("interrupted".into()), "cancelled".into()),
        target_projections(
            Some(Bson::Array(vec!["completed".into()])),
            Bson::Array(vec!["completed".into()]),
        ),
        (
            Some("completed".into()),
            "completed".into(),
            target_id.into(),
            "agt_foreign".into(),
        ),
        (
            Some("completed".into()),
            "completed".into(),
            "agt_foreign".into(),
            target_id.into(),
        ),
        (
            Some("completed".into()),
            "completed".into(),
            array_id.clone(),
            array_id,
        ),
    ]);
    for (status, retained, agent_id, retained_agent_id) in unsettled {
        let mut command = doc! {
            "_id": "retained-command", "agent_id": &agent_id,
            "scope": "retained-scope", "key_sha256": "a".repeat(64),
            "record": {"receipt": {"envelope": {"agent_id": &retained_agent_id}}, "status": &retained}
        };
        if let Some(status) = &status {
            command.insert("status", status.clone());
        }
        store
            .agent_commands
            .replace_one(doc! {"_id": "retained-command"}, command)
            .upsert(true)
            .await
            .unwrap();
        assert!(
            controller
                .prepare_retired_binding(&data.intent, &data.key)
                .await
                .is_err(),
            "accepted command projections {status:?}, {retained:?} for {agent_id:?}, {retained_agent_id:?}"
        );
        assert_eq!(
            store
                .bindings
                .preparations
                .count_documents(doc! {})
                .await
                .unwrap(),
            0
        );
    }
    store
        .agent_commands
        .update_one(
            doc! {"_id": "retained-command"},
            doc! {"$set": {
                "status": "interrupted", "record.status": "interrupted",
                "agent_id": target_id, "record.receipt.envelope.agent_id": target_id,
            }},
        )
        .await
        .unwrap();
    store
        .agent_commands
        .insert_one(doc! {
            "_id": "foreign-command", "agent_id": "agt_foreign", "status": "running",
            "scope": "foreign-scope", "key_sha256": "b".repeat(64),
            "record": {"receipt": {"envelope": {"agent_id": "agt_foreign"}}, "status": "running"}
        })
        .await
        .unwrap();
    let receipt = controller
        .prepare_retired_binding(&data.intent, &data.key)
        .await
        .unwrap();
    assert_eq!(receipt.previous, data.binding);
    assert_eq!(receipt.reserved.generation, target.generation + 1);
    assert_eq!(
        controller
            .prepare_retired_binding(&data.intent, &data.key)
            .await
            .unwrap(),
        receipt
    );
    client.database(&database).drop().await.unwrap();
}

pub(in crate::store::bindings::reprovision) fn completed_agent() -> Agent {
    let mut operation = AgentOperationRecord::new(
        1,
        1,
        1,
        AgentOperationIntent::send_message("fixture message"),
        AT.into(),
    )
    .unwrap();
    operation.mark_execution_observed(AT.into()).unwrap();
    serde_json::from_value(json!({
        "id":"agt_fixture", "worktree_id":"wkt_fixture", "workspace_id":"wks_fixture",
        "sandbox_id":"sbx_fixture", "owner":"owner", "creation_key":"fixture",
        "creation_fingerprint":"a".repeat(64),
        "profile":{"id":"agp_fixture","revision":1,"digest":"b".repeat(64),"content":{
            "isolated_agent":false,"thinking_effort":"low","permission_level":"guarded",
            "skills":[],"system_prompt":"fixture"}},
        "status":"stopped", "conversation":{"last_seq":3,"operation":operation,"queued_messages":[]},
        "work":{"step":"none","ready_at":AT,"next_fence":1,"attempts":0,"receipts":[],"cleanup_debt":[]},
        "created_at":AT,"updated_at":AT,"stopped_at":AT,"stop_reason":"sandbox_retired",
        "origin":{"type":"manual"},"revision":1
    })).unwrap()
}

#[test]
fn terminal_agent_keeps_valid_observed_operation_without_changing_history() {
    let agent = completed_agent();
    let original = serde_json::to_vec(&agent).unwrap();
    assert!(settled_agent(
        &agent,
        &agent_document(&agent).unwrap(),
        None
    ));
    assert_eq!(serde_json::to_vec(&agent).unwrap(), original);
    let mut without_operation = agent.clone();
    without_operation.conversation.operation = None;
    assert!(settled_agent(
        &without_operation,
        &agent_document(&without_operation).unwrap(),
        None,
    ));
    for status in [
        AgentStatus::Stopped,
        AgentStatus::Failed,
        AgentStatus::Deleted,
    ] {
        let mut terminal = agent.clone();
        terminal.status = status;
        assert!(
            settled_agent(&terminal, &agent_document(&terminal).unwrap(), None),
            "rejected {status:?}"
        );
    }
}

#[test]
fn preparation_rejects_unresolved_failed_or_malformed_operation_receipts() {
    for state in [
        AgentOperationDelivery::DispatchFenced,
        AgentOperationDelivery::WriteConfirmed,
        AgentOperationDelivery::PreWriteFailed,
        AgentOperationDelivery::RecoveryRequired,
        AgentOperationDelivery::RuntimeLost,
    ] {
        let mut agent = completed_agent();
        let mut operation = AgentOperationRecord::new(
            1,
            1,
            1,
            AgentOperationIntent::send_message("fixture message"),
            AT.into(),
        )
        .unwrap();
        let failure = || AgentOperationFailure::new("failed", "fixture", AT).unwrap();
        match state {
            AgentOperationDelivery::DispatchFenced => {}
            AgentOperationDelivery::WriteConfirmed => {
                operation.mark_write_confirmed(AT.into()).unwrap()
            }
            AgentOperationDelivery::PreWriteFailed => {
                operation.mark_pre_write_failed(failure()).unwrap()
            }
            AgentOperationDelivery::RecoveryRequired => {
                operation.require_recovery(failure()).unwrap()
            }
            AgentOperationDelivery::RuntimeLost => {
                operation.retire_lost_runtime(failure()).unwrap()
            }
            AgentOperationDelivery::ExecutionObserved => unreachable!(),
        }
        assert!(operation.validate().is_ok());
        agent.conversation.operation = Some(operation);
        assert!(
            !settled_agent(&agent, &agent_document(&agent).unwrap(), None),
            "accepted {state:?}"
        );
    }
    for field in [
        "missing_timestamp",
        "invalid_timestamp",
        "failed_at",
        "failure",
        "sequence",
        "intent",
    ] {
        let mut agent = completed_agent();
        let operation = agent.conversation.operation.as_mut().unwrap();
        match field {
            "missing_timestamp" => operation.execution_observed_at = None,
            "invalid_timestamp" => operation.execution_observed_at = Some("not-a-date".into()),
            "failed_at" => operation.failed_at = Some(AT.into()),
            "failure" => {
                operation.failure =
                    Some(AgentOperationFailure::new("failed", "fixture", AT).unwrap())
            }
            "sequence" => operation.sequence = 0,
            "intent" => {
                operation.intent = AgentOperationIntent::SendMessage {
                    payload_sha256: "invalid".into(),
                }
            }
            _ => unreachable!(),
        }
        assert!(
            !settled_agent(&agent, &agent_document(&agent).unwrap(), None),
            "accepted {field}"
        );
    }
}

#[test]
fn observed_operation_does_not_bypass_live_work_or_stop_intent() {
    for field in ["live", "stop", "turn", "queue"] {
        let mut agent = completed_agent();
        match field {
            "live" => agent.status = AgentStatus::Ready,
            "stop" => agent.requested_stop_reason = Some(AgentStopReason::Owner),
            "turn" => agent.conversation.active_turn = Some(1),
            "queue" => agent
                .conversation
                .queued_messages
                .push(QueuedAgentMessage::new(1, "queued".into(), AT.into()).unwrap()),
            _ => unreachable!(),
        }
        assert!(
            !settled_agent(&agent, &agent_document(&agent).unwrap(), None),
            "accepted {field}"
        );
    }
}

#[test]
fn retained_work_metadata_prevents_reprovision_even_with_a_settled_status() {
    let agent = completed_agent();
    for fields in [
        doc! {"work_pending": true},
        doc! {"work_lease_holder": "worker"},
        doc! {"record": {"work": {"cleanup_debt": [{"operation_id": "cleanup"}]}}},
    ] {
        let mut document = agent_document(&agent).unwrap();
        document.extend(fields);
        assert!(!settled_agent(&agent, &document, None));
    }
}

#[test]
fn terminal_agent_requires_settled_operation_custody() {
    let agent = completed_agent();
    let mut document = agent_document(&agent).unwrap();
    for retained in [
        Bson::Null,
        Bson::Document(doc! {"op_fence": 1_i32}),
        Bson::Document(doc! {"op_fence": 2_i64}),
    ] {
        document.insert("op_lease", retained);
        assert!(settled_agent(&agent, &document, None));
    }

    let mut lease = ActiveOpLease::successor(
        None,
        "agent-stop-fixture".into(),
        MajorOpKind::StopAgent,
        "fixture-worker".into(),
        0,
    )
    .unwrap();
    for phase in [OpExecPhase::Executing, OpExecPhase::FencingRollback] {
        lease.phase = phase;
        document.insert(
            "op_lease",
            crate::store::sandbox_mongo::record_bson(&lease).unwrap(),
        );
        assert!(
            !settled_agent(&agent, &document, None),
            "accepted {phase:?}"
        );
    }
    for malformed in [
        Bson::String("invalid".into()),
        Bson::Document(doc! {}),
        Bson::Document(doc! {"op_fence": 0_i64}),
        Bson::Document(doc! {"op_fence": 1_i64, "owner_member": "fixture-worker"}),
    ] {
        document.insert("op_lease", malformed);
        assert!(!settled_agent(&agent, &document, None));
    }
}

#[test]
fn deleted_agent_accepts_only_its_parents_retirement_operation() {
    let mut agent = completed_agent();
    agent.status = AgentStatus::Deleted;
    let mut document = agent_document(&agent).unwrap();
    let mut lease = ActiveOpLease::successor(
        None,
        "retirement-fixture".into(),
        MajorOpKind::RetireSandbox,
        "fixture-worker".into(),
        0,
    )
    .unwrap();
    lease.op_fence = 7;
    document.insert(
        "op_lease",
        crate::store::sandbox_mongo::record_bson(&lease).unwrap(),
    );
    assert!(settled_agent(&agent, &document, Some(&lease.op_id)));
    assert!(!settled_agent(&agent, &document, Some("other-retirement")));
    assert!(!settled_agent(&agent, &document, None));

    let mut operation = AgentOperationRecord::new(
        1,
        1,
        1,
        AgentOperationIntent::send_message("interrupted fixture message"),
        AT.into(),
    )
    .unwrap();
    agent.conversation.operation = Some(operation.clone());
    assert!(!settled_agent(&agent, &document, Some(&lease.op_id)));
    operation
        .retire_lost_runtime(AgentOperationFailure::new("runtime_lost", "fixture", AT).unwrap())
        .unwrap();
    agent.conversation.operation = Some(operation);
    assert!(settled_agent(&agent, &document, Some(&lease.op_id)));
    assert!(!settled_agent(&agent, &document, Some("other-retirement")));
    assert!(!settled_agent(
        &agent,
        &agent_document(&agent).unwrap(),
        Some(&lease.op_id)
    ));

    agent.status = AgentStatus::Stopped;
    assert!(!settled_agent(&agent, &document, Some(&lease.op_id)));
}

#[test]
fn stopped_agent_requires_its_exact_durable_stop_acknowledgement() {
    use crate::sandbox::agent_process_proof::DurableAgentControlReceipt;
    use crate::store::sandbox_mongo::record_bson;
    use layer3_adapter::wire::v4::{MutationProvenance, RuntimeIdentity, StopAgentReceipt};
    use layer3_adapter::{wire::FencedReceipt, AgentSlot};

    let mut agent = completed_agent();
    agent.stop_reason = Some(AgentStopReason::Owner);
    agent.stopped_at = Some(AT.into());
    agent.conversation.conversation_id = Some("retained-stop-fixture".into());
    let first = ActiveOpLease::successor(
        None,
        "agent-stop-fixture".into(),
        MajorOpKind::StopAgent,
        "original-worker".into(),
        0,
    )
    .unwrap();
    let lease = first.take_over("successor-worker".into(), 5_000).unwrap();
    assert_ne!(lease.originating_fence(), lease.op_fence);
    let receipt = DurableAgentControlReceipt::Stop {
        provenance: MutationProvenance {
            originating_fence: lease.originating_fence(),
            runtime: RuntimeIdentity {
                sandbox_id: agent.sandbox_id.to_string(),
                generation: 1,
                boot_id: "fixture-boot".into(),
                home_identity: "fixture-home".into(),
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
                slot: AgentSlot(agent.id.to_string()),
                live_processes: 0,
            },
        ),
    };
    let acknowledgement = doc! {
        "stop": {
            "agent_id": agent.id.as_str(),
            "workspace_id": agent.workspace_id.as_str(),
            "runtime": {
                "sandbox_id": agent.sandbox_id.as_str(),
                "generation": 1_i64,
                "boot_id": "fixture-boot",
                "home_identity": "fixture-home",
            },
            "operation_id": &lease.op_id,
            "originating_fence": lease.originating_fence() as i64,
            "completed_at": AT,
        },
        "worktree_id": agent.worktree_id.as_str(),
        "conversation_id": "retained-stop-fixture",
        "receipt": record_bson(&receipt).unwrap(),
    };
    let mut document = agent_document(&agent).unwrap();
    document.insert("op_lease", record_bson(&lease).unwrap());
    assert!(!settled_agent(&agent, &document, None));

    document.insert("owner_stop_acknowledgement", acknowledgement);
    assert!(settled_agent(&agent, &document, None));
    for (key, value) in [
        ("operation_id", Bson::String("foreign-stop".into())),
        ("originating_fence", Bson::Int64(lease.op_fence as i64)),
    ] {
        let mut changed = document.clone();
        changed
            .get_document_mut("owner_stop_acknowledgement")
            .unwrap()
            .get_document_mut("stop")
            .unwrap()
            .insert(key, value);
        assert!(!settled_agent(&agent, &changed, None), "accepted {key}");
    }
    let mut changed_runtime = document.clone();
    changed_runtime
        .get_document_mut("owner_stop_acknowledgement")
        .unwrap()
        .get_document_mut("stop")
        .unwrap()
        .get_document_mut("runtime")
        .unwrap()
        .insert("boot_id", "foreign-boot");
    assert!(!settled_agent(&agent, &changed_runtime, None));
    document.insert("work_pending", true);
    assert!(!settled_agent(&agent, &document, None));
}

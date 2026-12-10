use super::*;

pub(super) async fn exercise(segmented: bool) {
    use super::ScopedDeleteFixture;
    use crate::sandbox::agent_process_proof::RestartObservation;
    use crate::sandbox::agent_worker::ScheduleOutcome;
    use crate::store::skill_result_test_support::{assert_format, enable_segments};
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
    use layer2_core::sandbox::store::{
        AgentConversationStore as _, AgentLogPublicationIdentity, AgentLogStore as _,
        AgentMessageCheckpoint, AgentStopRequest, SandboxEventStore as _,
    };
    use layer2_core::sandbox::{
        AgentRestartControl, AgentRestartService, AgentUpdateOutcome, SandboxEventKind,
    };
    use layer2_core::{Authorization, Caller, Capability};
    use mongodb::bson::{deserialize_from_bson, serialize_to_document, Bson, Document};

    let fixture = ScopedDeleteFixture::new().await;
    let harness = &fixture.harness;
    let agent = harness.admit("restart-ready-event", Vec::new()).await;
    let candidate = fixture.candidate(&agent.id).await;
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
    let ready = harness.stored(&agent.id).await;
    let ready = if segmented {
        let adoption_store = harness
            .store
            .as_ref()
            .clone()
            .with_segment_adoption_enabled(true);
        enable_segments(&adoption_store, &ready).await;
        let authority = fixture.coordinator.local(&agent.id).await.unwrap();
        let key = AgentLogPublicationIdentity {
            key: "restart-ready-history-adoption".into(),
            appended_at: layer2_core::now_rfc3339(),
            fingerprint: [2; 32],
        };
        authority
            .run(adoption_store.append_agent_log_keyed(
                &agent.id,
                &key,
                AgentLogKind::AvailableCommandsSet {
                    commands: Vec::new(),
                },
            ))
            .await
            .unwrap()
            .unwrap();
        harness.stored(&agent.id).await
    } else {
        ready
    };
    assert_format(&harness.store, &agent.id, segmented).await;
    let startup_row = fixture.row(&agent.id).await;
    let startup_attachment = startup_row.get_document("runtime_attachment").unwrap();
    // The in-memory runtime allocates its output stream from the process identity.
    let previous_stream = uuid::Uuid::new_v5(
        &uuid::Uuid::NAMESPACE_OID,
        format!(
            "{}\0{}\0{}",
            startup_attachment.get_str("boot_id").unwrap(),
            startup_attachment.get_str("rt_op_id").unwrap(),
            agent.id.as_str(),
        )
        .as_bytes(),
    );
    let checkpoint = AgentMessageCheckpoint {
        version: 1,
        update_id: uuid::Uuid::new_v4().to_string(),
        update_fingerprint: "a".repeat(64),
        output: Some(layer3_adapter::RuntimeOutputSource {
            stream_id: previous_stream.to_string(),
            cursor: 1,
            native_conversation_id: ready.conversation.conversation_id.clone().unwrap(),
            payload_sha256: "b".repeat(64),
        }),
        native_conversation_id: ready.conversation.conversation_id.clone().unwrap(),
        runtime_generation: ready.conversation.runtime_generation.unwrap(),
        active_turn: None,
        after_seq: ready.conversation.last_seq,
        assembly: Default::default(),
        outcome: AgentUpdateOutcome {
            appended: vec![],
            turn_closed: false,
        },
    };
    let previous = harness
        .store
        .agent_message_checkpoint(&agent.id)
        .await
        .unwrap();
    let authority = fixture.coordinator.local(&agent.id).await.unwrap();
    authority
        .run(harness.store.commit_agent_message_update(
            ready.clone(),
            previous,
            checkpoint.clone(),
            None,
        ))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        harness
            .store
            .agent_message_checkpoint(&agent.id)
            .await
            .unwrap(),
        Some(checkpoint.clone())
    );
    let parent = doc! {"_id": agent.sandbox_id.as_str()};
    let sandboxes = fixture.database.collection::<Document>("sandboxes");
    let provision = ActiveOpLease::successor(
        None,
        "fixture-provision".into(),
        MajorOpKind::ProvisionSandbox,
        "fixture-member".into(),
        0,
    )
    .unwrap();
    assert_eq!(
        sandboxes
            .update_one(
                parent.clone(),
                doc! {"$set": {
                    "op_lease": serialize_to_document(&provision).unwrap(),
                }}
            )
            .await
            .unwrap()
            .matched_count,
        1,
    );
    harness
        .store
        .schedule_agent_stop(AgentStopRequest {
            target: AgentControlTarget::from(&ready),
            reason: AgentStopReason::Owner,
            requested_at: layer2_core::now_rfc3339(),
        })
        .await
        .unwrap();
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
    let stopped = harness.stored(&agent.id).await;
    assert_eq!(stopped.status, AgentStatus::Stopped);
    if !segmented {
        // A retained legacy history can predate its integrity checkpoint.
        assert_eq!(
            fixture
                .database
                .collection::<mongodb::bson::Document>("agents")
                .update_one(
                    doc! {"_id": agent.id.as_str()},
                    doc! {"$unset": {"agent_log_integrity_v1": ""}},
                )
                .await
                .unwrap()
                .matched_count,
            1
        );
    }

    let service = AgentRestartService::new(
        harness.store.clone(),
        Arc::new(RestartObservation {
            store: harness.store.clone(),
        }),
    );
    let caller = Caller {
        subject: agent.owner.clone(),
        authorization: Authorization::new([Capability::UseOwnSandboxes]),
    };
    let changing = ActiveOpLease::successor(
        Some(&provision),
        "fixture-provisioning".into(),
        MajorOpKind::ProvisionSandbox,
        "fixture-member".into(),
        mongodb::bson::DateTime::now().timestamp_millis(),
    )
    .unwrap();
    assert_eq!(
        sandboxes
            .update_one(
                parent.clone(),
                doc! {"$set": {
                    "status": "provisioning", "record.status": "provisioning",
                    "op_lease": serialize_to_document(&changing).unwrap(),
                }}
            )
            .await
            .unwrap()
            .matched_count,
        1,
    );
    assert!(harness
        .store
        .get_sandbox(&agent.sandbox_id)
        .await
        .unwrap()
        .unwrap()
        .in_flight_operation()
        .is_some());
    assert!(service
        .restart(&caller, &agent.id, "parent-provisioning")
        .await
        .is_err());
    assert_eq!(harness.stored(&agent.id).await, stopped);
    assert_eq!(
        sandboxes
            .update_one(
                parent,
                doc! {"$set": {
                    "status": "active", "record.status": "active",
                    "op_lease": serialize_to_document(&provision).unwrap(),
                }}
            )
            .await
            .unwrap()
            .matched_count,
        1,
    );
    let settled_parent = harness
        .store
        .get_sandbox(&agent.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(settled_parent.operation_lease(), Some(&provision));
    assert!(settled_parent.in_flight_operation().is_none());

    let accepted = service
        .restart(&caller, &agent.id, "ready-event")
        .await
        .unwrap();
    let restarting = harness.stored(&agent.id).await;
    assert_eq!(restarting.status, AgentStatus::Restarting);
    assert_eq!(restarting.conversation, stopped.conversation);
    let admitted = fixture.row(&agent.id).await;
    assert_eq!(
        deserialize_from_bson::<Option<uuid::Uuid>>(
            admitted.get("control_restart_stream_v1").unwrap().clone()
        )
        .unwrap(),
        Some(previous_stream)
    );
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
    let restarted = harness.stored(&agent.id).await;
    assert_eq!(restarted.status, AgentStatus::Ready);
    assert_format(&harness.store, &agent.id, segmented).await;
    assert_eq!(
        restarted.conversation.runtime_generation,
        Some(accepted.next_incarnation)
    );
    let row = fixture.row(&agent.id).await;
    let attachment = row.get_document("runtime_attachment").unwrap();
    assert_eq!(
        attachment.get_i64("conversation_generation").unwrap(),
        i64::try_from(accepted.next_incarnation).unwrap()
    );
    assert_eq!(attachment.get("stream_id"), Some(&Bson::Null));
    assert_eq!(
        attachment.get_str("boot_id").unwrap(),
        startup_attachment.get_str("boot_id").unwrap()
    );
    assert_ne!(
        attachment.get_str("rt_op_id").unwrap(),
        startup_attachment.get_str("rt_op_id").unwrap()
    );
    assert!(!row
        .get_document("agent_restart_open_qualification")
        .unwrap()
        .contains_key("stream_id"));
    assert!(harness
        .store
        .agent_message_checkpoint(&agent.id)
        .await
        .unwrap()
        .is_none_or(|checkpoint| checkpoint.output.is_none()));
    assert_eq!(
        service
            .restart(&caller, &agent.id, "ready-event")
            .await
            .unwrap(),
        accepted
    );
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Idle);
    let history = harness
        .store
        .agent_log(&agent.id, stopped.conversation.last_seq, 10)
        .await
        .unwrap();
    assert_eq!(
        history
            .into_iter()
            .map(|entry| entry.kind)
            .collect::<Vec<_>>(),
        [
            AgentLogKind::ConversationOpened {
                conversation_id: stopped.conversation.conversation_id.unwrap(),
                runtime_generation: accepted.next_incarnation,
            },
            AgentLogKind::StatusChanged {
                from: AgentStatus::Restarting,
                to: AgentStatus::Ready,
            },
        ]
    );
    let events = harness
        .store
        .sandbox_events(&agent.sandbox_id, 0, 100)
        .await
        .unwrap();
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(
                &event.kind,
                SandboxEventKind::AgentStatusChanged {
                    agent_id,
                    from: AgentStatus::Restarting,
                    to: AgentStatus::Ready,
                } if agent_id == &agent.id
            ))
            .count(),
        1
    );
    fixture.database.drop().await.unwrap();
}

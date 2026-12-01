use super::*;

pub(super) async fn exercise(segmented: bool) {
    use super::ScopedDeleteFixture;
    use crate::sandbox::agent_process_proof::RestartObservation;
    use crate::sandbox::agent_worker::ScheduleOutcome;
    use crate::store::skill_result_test_support::{assert_format, enable_segments};
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
    use layer2_core::sandbox::store::{
        AgentLogPublicationIdentity, AgentLogStore as _, AgentStopRequest, SandboxEventStore as _,
    };
    use layer2_core::sandbox::{AgentRestartControl, AgentRestartService, SandboxEventKind};
    use layer2_core::{Authorization, Caller, Capability};
    use mongodb::bson::{serialize_to_document, Document};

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
    let parent = doc! {"_id": agent.sandbox_id.as_str()};
    let sandboxes = fixture.database.collection::<Document>("sandboxes");
    let active = harness
        .store
        .get_sandbox(&agent.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let home = active
        .lifecycle
        .home
        .as_ref()
        .unwrap()
        .attachment()
        .unwrap();
    let home_identity = home.identity().unwrap();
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
    let pause = ActiveOpLease::successor(
        Some(&provision),
        "fixture-pause".into(),
        MajorOpKind::PauseSandbox,
        "fixture-member".into(),
        mongodb::bson::DateTime::now().timestamp_millis(),
    )
    .unwrap();
    assert_eq!(
        sandboxes
            .update_one(
                parent.clone(),
                doc! {"$set": {
                    "status": "pausing", "record.status": "pausing",
                    "op_lease": serialize_to_document(&pause).unwrap(),
                    "record.lifecycle.home_recovery": {
                        "home_identity": home_identity,
                        "source_generation": i64::try_from(active.lifecycle.runtime_generation_high_water).unwrap(),
                    },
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
        .restart(&caller, &agent.id, "parent-pausing")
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
                }, "$unset": {"record.lifecycle.home_recovery": ""}}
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
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
    let restarted = harness.stored(&agent.id).await;
    assert_eq!(restarted.status, AgentStatus::Ready);
    assert_format(&harness.store, &agent.id, segmented).await;
    assert_eq!(
        restarted.conversation.runtime_generation,
        Some(accepted.next_incarnation)
    );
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

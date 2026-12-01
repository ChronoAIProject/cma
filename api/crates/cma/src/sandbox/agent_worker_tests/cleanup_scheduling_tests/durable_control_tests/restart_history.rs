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

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn historical_owner_stop_restart_settles_turn_and_budget_once() {
    for segmented in [false, true] {
        Box::pin(exercise_historical_turn(segmented)).await;
    }
}

async fn exercise_historical_turn(segmented: bool) {
    use super::ScopedDeleteFixture;
    use crate::sandbox::agent_process_proof::RestartObservation;
    use crate::sandbox::agent_worker::ScheduleOutcome;
    use crate::store::{
        budget_test_fixture::OwnerStopBudgetFixture,
        skill_result_test_support::{assert_format, enable_segments},
    };
    use layer2_core::sandbox::store::{AgentLogPublicationIdentity, AgentStopRequest};
    use layer2_core::sandbox::{
        AgentLogEntry, AgentRestartControl, AgentRestartService, AgentServiceError,
    };
    use layer2_core::{Authorization, Caller, Capability};
    use mongodb::bson::{serialize_to_document, Document};

    let fixture = ScopedDeleteFixture::new().await;
    let harness = &fixture.harness;
    let store = harness.store.clone();
    let agent = harness.admit("historical-stop-turn", Vec::new()).await;
    let candidate = fixture.candidate(&agent.id).await;
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
    let ready = harness.stored(&agent.id).await;
    store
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

    // The historical writer retained an unfinished turn after a successful
    // physical Stop. Seed that legacy state using the real receiver receipt.
    let turn = stopped.conversation.last_seq + 1;
    let history = fixture.database.collection::<Document>("agent_log");
    for (seq, kind) in [
        (
            turn,
            AgentLogKind::TurnStarted {
                model: None,
                turn_sequence: turn,
                origin_key: None,
            },
        ),
        (
            turn + 1,
            AgentLogKind::OwnerMessage {
                content: "Retained test turn".into(),
            },
        ),
    ] {
        let entry = AgentLogEntry {
            agent_id: agent.id.clone(),
            seq,
            appended_at: stopped.stopped_at.clone().unwrap(),
            kind,
        };
        history
            .insert_one(doc! {
                "_id": format!("{}:{seq:020}", agent.id),
                "document_schema_version": 1_i64,
                "agent_id": agent.id.as_str(),
                "seq": i64::try_from(seq).unwrap(),
                "record": serialize_to_document(&entry).unwrap(),
            })
            .await
            .unwrap();
    }
    let agents = fixture.database.collection::<Document>("agents");
    let filter = doc! {"_id": agent.id.as_str()};
    let end = i64::try_from(turn + 1).unwrap();
    assert_eq!(
        agents
            .update_one(
                filter.clone(),
                doc! {
                    "$set": {"last_seq": end, "record.conversation.last_seq": end,
                             "record.conversation.active_turn": i64::try_from(turn).unwrap()},
                    "$unset": {"agent_log_integrity_v1": "", "agent_message_checkpoint": ""},
                }
            )
            .await
            .unwrap()
            .matched_count,
        1
    );
    let historical = harness.stored(&agent.id).await;
    if segmented {
        let adoption_store = store.as_ref().clone().with_segment_adoption_enabled(true);
        enable_segments(&adoption_store, &historical).await;
        let authority = fixture.coordinator.local(&agent.id).await.unwrap();
        let key = AgentLogPublicationIdentity {
            key: "historical-stop-turn-adoption".into(),
            appended_at: layer2_core::now_rfc3339(),
            fingerprint: [3; 32],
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
    }
    let historical = harness.stored(&agent.id).await;
    assert_eq!(historical.conversation.active_turn, Some(turn));
    assert_format(&store, &agent.id, segmented).await;
    let budget = OwnerStopBudgetFixture::reserve(&store, &historical, turn).await;
    let service = AgentRestartService::new(
        store.clone(),
        Arc::new(RestartObservation {
            store: store.clone(),
        }),
    );
    let caller = Caller {
        subject: agent.owner.clone(),
        authorization: Authorization::new([Capability::UseOwnSandboxes]),
    };
    let original = fixture.row(&agent.id).await;
    let proof = original.get_document("owner_stop_acknowledgement").unwrap();
    let mut mismatched = proof.clone();
    mismatched
        .get_document_mut("stop")
        .unwrap()
        .insert("operation_id", "unrelated-stop");
    let requests_before = harness.backend.requests().await.len();
    for (change, expected) in [
        (
            doc! {"$unset": {"owner_stop_acknowledgement": ""}},
            AgentServiceError::RestartTurnUnsettled,
        ),
        (
            doc! {"$set": {"owner_stop_acknowledgement": mismatched}},
            AgentServiceError::ControlConflict,
        ),
    ] {
        assert_eq!(
            agents
                .update_one(filter.clone(), change)
                .await
                .unwrap()
                .matched_count,
            1
        );
        let before = fixture.row(&agent.id).await;
        assert_eq!(
            service
                .restart(&caller, &agent.id, "historical-restart")
                .await,
            Err(expected)
        );
        assert_eq!(fixture.row(&agent.id).await, before);
        assert_eq!(harness.backend.requests().await.len(), requests_before);
        budget.assert_held(&store).await;
    }
    assert_eq!(
        agents
            .update_one(filter, doc! {"$set": {"owner_stop_acknowledgement": proof}})
            .await
            .unwrap()
            .matched_count,
        1
    );
    let accepted = service
        .restart(&caller, &agent.id, "historical-restart")
        .await
        .unwrap();
    let restarting = harness.stored(&agent.id).await;
    assert_eq!(restarting.status, AgentStatus::Restarting);
    assert_eq!(restarting.conversation.active_turn, None);
    assert_eq!(
        restarting.conversation.last_seq,
        historical.conversation.last_seq + 1
    );
    assert_eq!(
        restarting.conversation.conversation_id,
        historical.conversation.conversation_id
    );
    budget.assert_settled_once(&store).await;
    assert_eq!(
        service
            .restart(&caller, &agent.id, "historical-restart")
            .await
            .unwrap(),
        accepted
    );
    assert_eq!(harness.stored(&agent.id).await, restarting);
    assert_eq!(harness.backend.requests().await.len(), requests_before);
    budget.assert_settled_once(&store).await;
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
    assert_eq!(harness.stored(&agent.id).await.status, AgentStatus::Ready);
    let entries = store
        .agent_log(&agent.id, historical.conversation.last_seq, 10)
        .await
        .unwrap();
    assert_eq!(
        entries[0].kind,
        AgentLogKind::TurnInterrupted {
            turn_sequence: turn
        }
    );
    assert_eq!(
        entries
            .iter()
            .filter(|entry| matches!(entry.kind, AgentLogKind::TurnInterrupted { .. }))
            .count(),
        1
    );
    budget.assert_settled_once(&store).await;
    fixture.database.drop().await.unwrap();
}

use super::*;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn runtime_loss_recovers_checkpoint_agents_preserves_history_and_stops_newer_agents() {
    let (client, name, store) = database().await;
    let (mut sandbox, mut live) = checkpoint_fixture(&store, "sbx_recover").await;
    let original_image = format!("registry.example/runtime@sha256:{}", "a".repeat(64));
    let previous = sandbox.revision;
    sandbox.runtime.as_mut().unwrap().runtime_version = original_image.clone();
    sandbox.revision += 1;
    store.save_sandbox(previous, sandbox.clone()).await.unwrap();
    for kind in [
        AgentLogKind::OperationDeliveryChanged {
            operation_sequence: 2,
            operation: layer2_core::sandbox::AgentOperationKind::SendMessage,
            state: AgentOperationDelivery::DispatchFenced,
        },
        AgentLogKind::TurnStarted {
            model: None,
            turn_sequence: 3,
            origin_key: None,
        },
        AgentLogKind::OwnerMessage {
            content: "Preserve this owner's work.".into(),
        },
    ] {
        store
            .append_agent_log(&live.id, BEFORE.into(), kind)
            .await
            .unwrap();
    }
    live = store.get_agent(&live.id).await.unwrap().unwrap();
    live.status = AgentStatus::Working;
    live.conversation.active_turn = Some(3);
    live.conversation.operation = Some(
        AgentOperationRecord::new(
            2,
            1,
            3,
            AgentOperationIntent::send_message("Preserve this owner's work."),
            BEFORE.into(),
        )
        .unwrap(),
    );
    let mut turn = ActiveOpLease::successor(
        None,
        "interrupted-turn".into(),
        MajorOpKind::Turn,
        "old-worker".into(),
        (layer2_core::seconds_from_rfc3339(BEFORE).unwrap() * 1_000) as i64,
    )
    .unwrap();
    turn.lease_until_ms = (layer2_core::seconds_from_rfc3339(OBSERVED).unwrap() * 1_000) as i64;
    live.hydrate_operation_lease(Some(turn.clone()));
    let mut fields = agent_replacement_fields(&live).unwrap();
    fields.insert("op_lease", mongodb::bson::serialize_to_bson(&turn).unwrap());
    fields.insert("op_fence", i64::try_from(turn.op_fence).unwrap());
    store
        .agents
        .update_one(doc! { "_id": live.id.as_str() }, doc! { "$set": fields })
        .await
        .unwrap();
    let newer = ready_agent(&sandbox, "agt_newer_checkpoint");
    insert_agent(&store, &newer, BEFORE).await;
    let mut terminal = ready_agent(&sandbox, "agt_already_stopped");
    terminal
        .transition(
            AgentStatus::Stopped,
            BEFORE.into(),
            Some(AgentStopReason::Owner),
        )
        .unwrap();
    insert_agent(&store, &terminal, BEFORE).await;
    let old_logs = store.agent_log(&live.id, 0, 100).await.unwrap();
    assert_eq!(
        store.recover_runtime_loss(loss(&sandbox)).await.unwrap(),
        SandboxRuntimeLossOutcome::RecoveryScheduled
    );
    let recovered = store.get_sandbox(&sandbox.id).await.unwrap().unwrap();
    assert_eq!(recovered.status, SandboxStatus::Reviving);
    assert_eq!(recovered.runtime, None);
    assert!(recovered.lifecycle.suspended_runtime.is_none());
    assert_eq!(
        runtime_loss_image(&store, &recovered)
            .await
            .unwrap()
            .as_deref(),
        Some(original_image.as_str())
    );
    let mut stale = recovered.clone();
    stale.revision -= 1;
    assert_eq!(
        runtime_loss_image(&store, &stale).await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(
        recovered.lifecycle.checkpoints,
        sandbox.lifecycle.checkpoints
    );
    assert_eq!(recovered.profile, sandbox.profile);
    assert_eq!(recovered.credential, sandbox.credential);
    let parked = store.get_agent(&live.id).await.unwrap().unwrap();
    assert_eq!(parked.status, AgentStatus::Paused);
    assert_eq!(parked.conversation.runtime_generation, Some(2));
    assert_eq!(parked.conversation.active_turn, None);
    assert_eq!(parked.work.lease, None);
    assert!(parked.work.is_settled());
    let operation = parked.conversation.operation.unwrap();
    assert_eq!(operation.state, AgentOperationDelivery::RuntimeLost);
    assert_eq!(operation.write_confirmed_at, None);
    let logs = store.agent_log(&live.id, 0, 100).await.unwrap();
    assert_eq!(&logs[..old_logs.len()], old_logs.as_slice());
    assert_eq!(logs.last().unwrap().seq, parked.conversation.last_seq);
    assert!(logs.iter().any(|entry| matches!(
        entry.kind,
        AgentLogKind::RuntimeGenerationRetired {
            previous_generation: 1,
            runtime_generation: 2,
        }
    )));
    let stopped = store.get_agent(&newer.id).await.unwrap().unwrap();
    assert_eq!(stopped.status, AgentStatus::Stopped);
    assert_eq!(stopped.stop_reason, Some(AgentStopReason::RuntimeLost));
    assert_eq!(
        store.get_agent(&terminal.id).await.unwrap(),
        Some(terminal.clone())
    );
    let terminal_row = store
        .agents
        .find_one(doc! { "_id": terminal.id.as_str() })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(terminal_row.get_i64("sandbox_recovery_fence").unwrap(), 1);
    let events = store.sandbox_events(&sandbox.id, 0, 100).await.unwrap();
    assert_eq!(events.len(), 3);
    assert_eq!(events.last().unwrap().seq, 3);
    assert_eq!(
        store.recover_runtime_loss(loss(&sandbox)).await.unwrap(),
        SandboxRuntimeLossOutcome::Superseded
    );
    assert_eq!(store.agent_log(&live.id, 0, 100).await.unwrap(), logs);
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn runtime_loss_without_checkpoint_fails_bound_and_unbound_active_sandboxes() {
    let (client, name, store) = database().await;
    for bound in [true, false] {
        let (mut sandbox, agent) = fixture(&store, &format!("sbx_no_checkpoint_{bound}")).await;
        if !bound {
            sandbox.runtime = None;
            store
                .sandboxes
                .update_one(
                    doc! { "_id": sandbox.id.as_str() },
                    doc! { "$set": sandbox_replacement_fields(&sandbox).unwrap() },
                )
                .await
                .unwrap();
        }
        assert_eq!(
            store.recover_runtime_loss(loss(&sandbox)).await.unwrap(),
            SandboxRuntimeLossOutcome::Failed
        );
        let failed = store.get_sandbox(&sandbox.id).await.unwrap().unwrap();
        assert_eq!(failed.status, SandboxStatus::Failed);
        assert_eq!(failed.failure.as_ref().unwrap().class, "runtime_lost");
        assert_eq!(failed.runtime, None);
        assert!(failed.in_flight_operation().is_none());
        assert!(failed.work.lease.is_none());
        assert_eq!(
            store.get_agent(&agent.id).await.unwrap().unwrap().status,
            AgentStatus::Stopped
        );
        let events = store.sandbox_events(&sandbox.id, 0, 10).await.unwrap();
        assert!(matches!(
            events.last().unwrap().kind,
            SandboxEventKind::Failed { .. }
        ));
    }
    client.database(&name).drop().await.unwrap();
}

async fn seed_runtime_loss_predecessor(
    store: &MongoSandboxStore,
    expected_revision: u64,
    sandbox: &Sandbox,
) {
    let lease = sandbox.in_flight_operation().unwrap();
    let mut fields = sandbox_replacement_fields(sandbox).unwrap();
    fields.extend(doc! {
        "op_lease": mongodb::bson::serialize_to_document(lease).unwrap(),
        "owner_epoch": 1_i64,
        "rollback_image": sandbox.lifecycle.rollback_image.as_deref(),
    });
    // Recovery starts from an already-admitted operation. Write the aggregate
    // and its numbered custody together so every read sees a valid predecessor.
    let mut session = store.client.start_session().await.unwrap();
    start_transaction(&mut session).await.unwrap();
    let updated = store
        .sandboxes
        .update_one(
            doc! { "_id": sandbox.id.as_str(), "revision": i64::try_from(expected_revision).unwrap() },
            doc! { "$set": fields },
        )
        .session(&mut session)
        .await
        .unwrap();
    assert_eq!(updated.matched_count, 1);
    crate::store::sandbox_usage::save::record_saved(
        store,
        &mut session,
        sandbox,
        expected_revision,
    )
    .await
    .map_err(|error| match error {
        crate::store::sandbox_events::TransactionEventError::Domain(error) => error.to_string(),
        crate::store::sandbox_events::TransactionEventError::Driver(error) => error.to_string(),
    })
    .unwrap();
    session.commit_transaction().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn runtime_loss_preserves_pause_revive_and_manual_update_intent_under_new_authority() {
    let (client, name, store) = database().await;
    let reader = MongoSandboxStore::open(&client, &name).await.unwrap();
    let target_image = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
    for mode in ["pause", "revive", "manual_update"] {
        let (mut sandbox, _agent) = checkpoint_fixture(&store, &format!("sbx_mid_{mode}")).await;
        let mut revision = sandbox.revision;
        if mode == "manual_update" {
            use crate::store::sandbox_mongo_integration_tests::native_home_fixture::native_home;

            let home = native_home(&sandbox.id);
            let runtime = sandbox.runtime.as_mut().unwrap();
            runtime.boot_id = Some("a".repeat(32));
            runtime.runtime_id = "agent-sandbox:member:controller-fixture".into();
            runtime.runtime_version = home
                .native_pool
                .as_ref()
                .unwrap()
                .request
                .pool
                .spec
                .image
                .uri
                .clone();
            sandbox.lifecycle.home = Some(Box::new(home));
            sandbox
                .request_runtime_update(target_image.clone(), false, BEFORE.into())
                .unwrap();
            store.save_sandbox(revision, sandbox.clone()).await.unwrap();
            revision = sandbox.revision;
        } else {
            retain_home(&mut sandbox);
        }
        match mode {
            "pause" => {
                let lease =
                    sandbox_operation(&sandbox, MajorOpKind::PauseSandbox, "loss-pause", BEFORE);
                sandbox.begin_pause(BEFORE.into(), None, lease).unwrap();
            }
            "revive" => {
                let mut binding = sandbox.runtime.take().unwrap();
                binding.boot_id = Some("a".repeat(32));
                sandbox.status = SandboxStatus::Paused;
                sandbox.lifecycle.suspended_runtime = Some(Box::new(binding.clone()));
                sandbox.work.settle(BEFORE.into());
                let lease =
                    sandbox_operation(&sandbox, MajorOpKind::ReviveSandbox, "loss-revive", BEFORE);
                sandbox
                    .begin_revive(
                        SandboxReviveCause::ExplicitRequest,
                        BEFORE.into(),
                        lease.clone(),
                    )
                    .unwrap();
                let generation = sandbox
                    .reserve_lifecycle_runtime_generation(
                        2,
                        &lease.owner_member,
                        lease.op_fence,
                        BEFORE.into(),
                    )
                    .unwrap();
                binding.provision_generation = Some(generation);
                binding.boot_id = Some("b".repeat(32));
                binding.bound_at = BEFORE.into();
                sandbox
                    .bind_lifecycle_runtime(
                        binding,
                        &lease.owner_member,
                        lease.op_fence,
                        BEFORE.into(),
                    )
                    .unwrap();
            }
            "manual_update" => {
                let lease = sandbox_operation(
                    &sandbox,
                    MajorOpKind::UpdateSandboxImage,
                    "explicit-update",
                    BEFORE,
                );
                sandbox
                    .begin_image_rotation(target_image.clone(), BEFORE.into(), lease)
                    .unwrap();
            }
            _ => unreachable!(),
        }
        seed_runtime_loss_predecessor(&store, revision, &sandbox).await;
        let old = sandbox.in_flight_operation().unwrap();
        assert_eq!(
            reader.get_sandbox(&sandbox.id).await.unwrap(),
            Some(sandbox.clone()),
            "{mode}"
        );
        let home = sandbox.retained_home_recovery().unwrap();
        assert_eq!(
            store.recover_runtime_loss(loss(&sandbox)).await.unwrap(),
            SandboxRuntimeLossOutcome::RecoveryScheduled,
            "{mode}"
        );
        let next = reader.get_sandbox(&sandbox.id).await.unwrap().unwrap();
        let (expected_status, expected_kind) = if mode == "manual_update" {
            (SandboxStatus::Rotating, MajorOpKind::UpdateSandboxImage)
        } else {
            (SandboxStatus::Reviving, MajorOpKind::ReviveSandbox)
        };
        assert_eq!(next.status, expected_status);
        assert_eq!(next.runtime, None);
        let lease = next.in_flight_operation().unwrap();
        assert_eq!(lease.op_kind, expected_kind);
        assert_eq!(lease.op_fence, old.op_fence + 1, "{mode}");
        assert_eq!(lease.owner_member, "unclaimed", "{mode}");
        if mode == "pause" {
            assert_ne!(lease.op_id, old.op_id);
            assert_eq!(lease.originating_fence(), lease.op_fence);
            assert_eq!(lease.phase, OpExecPhase::Executing);
        } else {
            assert_eq!(lease.op_id, old.op_id, "{mode}");
            assert_eq!(lease.originating_fence(), old.originating_fence(), "{mode}");
            assert_eq!(lease.deadline_at_ms, old.deadline_at_ms, "{mode}");
            assert_eq!(lease.phase, old.phase, "{mode}");
        }
        let retained = next.retained_home_recovery().unwrap();
        assert_eq!(retained.home_identity, home.home_identity);
        assert_eq!(retained.resume_pause.is_some(), mode == "pause");
        if mode == "manual_update" {
            assert_eq!(
                next.admitted_runtime_update_target(),
                Some(target_image.as_str())
            );
            assert_eq!(
                next.lifecycle.rollback_image,
                sandbox.lifecycle.rollback_image
            );
            assert_eq!(
                next.runtime_update_request(),
                sandbox.runtime_update_request()
            );
            assert!(!next.runtime_update_request().unwrap().automatic);
        }
        assert_eq!(next.lifecycle.checkpoints, sandbox.lifecycle.checkpoints);
        assert_eq!(
            store.recover_runtime_loss(loss(&sandbox)).await.unwrap(),
            SandboxRuntimeLossOutcome::Superseded
        );
        assert_eq!(reader.get_sandbox(&sandbox.id).await.unwrap(), Some(next));
    }
    client.database(&name).drop().await.unwrap();
}

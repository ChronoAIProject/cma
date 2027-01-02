use super::super::agents::paused_agent_successor;
use super::*;
use crate::store::agent_log_segments::{read_format, transaction_scope::StoreScope};
use crate::store::agents::read_agent;
use crate::store::sandbox_maintenance::mongo_integration_tests::{database, ready_agent};
use crate::store::sandbox_mongo_integration_tests::sandbox_lifecycle_tests::active_pause_fixture;
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::store::{
    AgentLogStore, SandboxEventStore, SandboxLifecycleCommandStore, SandboxStore,
};
use layer2_core::sandbox::{Agent, AgentLogKind, AgentStatus, AgentWorkState};

#[test]
fn retained_revive_start_uses_a_strict_server_deadline() {
    assert_eq!(
        super::super::executing_before_deadline(),
        doc! { "$expr": { "$lt": [{ "$toLong": "$$NOW" }, "$op_lease.deadline_at_ms"] } }
    );
}

#[test]
fn revive_credential_renewal_preserves_optional_record_and_identity() {
    use super::super::{capture_revive_credential_renewal, ReviveCredentialRenewal};
    use layer2_core::sandbox::{SandboxCredentialSource, SandboxServiceGrant};

    let mut sandbox = MongoSandboxStore::retained_pause_fixture_sandbox();
    sandbox.credential.key_generation = 7;

    let current = sandbox.credential.current.as_mut().unwrap();
    current.generation = 7;
    current.expires_at = "1970-01-01T00:00:02Z".into();
    assert!(capture_revive_credential_renewal(&sandbox, 1_999)
        .unwrap()
        .is_none());
    assert!(capture_revive_credential_renewal(&sandbox, 2_000)
        .unwrap()
        .is_some());
    assert!(matches!(
        capture_revive_credential_renewal(&sandbox, -1),
        Err(ApplyError::Domain(SandboxStoreError::Conflict))
    ));

    sandbox.credential.service_grants.push(SandboxServiceGrant {
        services: Vec::new(),
        authorized_by: sandbox.owner.clone(),
        authorized_at: "1970-01-01T00:00:00Z".into(),
        credential_generation_floor: 7,
    });
    assert!(capture_revive_credential_renewal(&sandbox, 1_999)
        .unwrap()
        .is_some());

    sandbox.credential.key_generation = u64::MAX;
    assert!(matches!(
        capture_revive_credential_renewal(&sandbox, 1_999),
        Err(ApplyError::Domain(SandboxStoreError::Conflict))
    ));
    sandbox.credential.source = SandboxCredentialSource::Provided {
        key_sha256: "a".repeat(64),
    };
    assert!(capture_revive_credential_renewal(&sandbox, -1)
        .unwrap()
        .is_none());

    sandbox.credential.source = SandboxCredentialSource::Managed;
    sandbox.credential.key_generation = 7;
    sandbox.credential.service_grants.clear();
    sandbox.credential.current = None;
    let renewal = capture_revive_credential_renewal(&sandbox, 1_000)
        .unwrap()
        .unwrap();
    let record = bson::serialize_to_document(&renewal).unwrap();
    assert_eq!(
        record.keys().map(String::as_str).collect::<Vec<_>>(),
        ["generation", "scope_sha256"],
    );
    assert_eq!(record.get_i64("generation").unwrap(), 8);
    assert_eq!(record.get_str("scope_sha256").unwrap().len(), 64);
    assert_eq!(
        ReviveCredentialRenewal::admitted(&doc! {}, &sandbox).unwrap(),
        None,
    );
    assert_eq!(
        ReviveCredentialRenewal::admitted(&doc! {"op_revive_credential_renewal": Bson::Null}, &sandbox)
            .unwrap(),
        None,
    );
    assert_eq!(
        ReviveCredentialRenewal::admitted(&doc! {"op_revive_credential_renewal": &record}, &sandbox)
            .unwrap(),
        Some(8),
    );
    let mut stale = record.clone();
    stale.insert("generation", 7_i64);
    let mut wrong_scope = record.clone();
    wrong_scope.insert("scope_sha256", "foreign");
    for invalid in [stale, wrong_scope] {
        assert!(matches!(
            ReviveCredentialRenewal::admitted(&doc! {"op_revive_credential_renewal": invalid}, &sandbox),
            Err(SandboxStoreError::Conflict)
        ));
    }
    let mut unknown = record;
    unknown.insert("unexpected", true);
    assert!(matches!(
        ReviveCredentialRenewal::admitted(&doc! {"op_revive_credential_renewal": unknown}, &sandbox),
        Err(SandboxStoreError::Corrupt(_))
    ));
}

#[test]
fn settled_lost_revive_distinguishes_missing_evidence_and_decode_failure() {
    use cma_core_store::retained_provider_readback::settled_loss_rollback;
    use layer2_core::sandbox::SandboxHomeRecovery;
    use layer3_adapter::{RuntimeHandle, RuntimeTransitionAction, RuntimeTransitionPermit};

    let mut sandbox = MongoSandboxStore::retained_pause_fixture_sandbox();
    let mut source = sandbox.runtime.take().unwrap();
    source.provision_generation = Some(4);
    source.boot_id = None;
    sandbox.status = SandboxStatus::Paused;
    sandbox.lifecycle.runtime_generation_high_water = 5;
    sandbox.lifecycle.suspended_runtime = Some(Box::new(source.clone()));
    sandbox.lifecycle.home_recovery = Some(Box::new(SandboxHomeRecovery {
        home_identity: "retained-home".into(),
        source_generation: 4,
        resume_pause: None,
    }));

    let unlaunched = doc! {
        "op_committed_phase": "fencing_rollback",
        "op_revive_rollback_sha256": "",
        "op_rollback_cause": "deadline",
        "runtime_image": &source.runtime_version,
    };
    assert!(settled_loss_rollback(&sandbox, &unlaunched).unwrap());
    for field in [
        "op_runtime_transition_permit",
        "op_revive_dispatch",
        "op_revive_rollback_suspend_permit",
    ] {
        let mut present_but_invalid = unlaunched.clone();
        present_but_invalid.insert(field, Bson::Null);
        assert!(!settled_loss_rollback(&sandbox, &present_but_invalid).unwrap());
    }

    sandbox.lifecycle.home_recovery.as_mut().unwrap().source_generation = 5;
    sandbox.lifecycle.suspended_runtime.as_mut().unwrap().provision_generation = Some(5);
    let dispatch = doc! {
        "runtime_id": &source.runtime_id,
        "boot_id": "replacement",
        "home_identity": "retained-home",
        "payload_sha256": "dispatch",
    };
    let permit = RuntimeTransitionPermit {
        runtime: RuntimeHandle(source.runtime_id),
        generation: 4,
        controller_uid: "controller".into(),
        resource_version: "original-version".into(),
        operation_id: "operation".into(),
        action: RuntimeTransitionAction::Resume,
    };
    let mut dispatched = unlaunched.clone();
    dispatched.insert("op_revive_dispatch", dispatch);
    dispatched.insert(
        "op_runtime_transition_permit",
        bson::serialize_to_bson(&permit).unwrap(),
    );
    assert!(settled_loss_rollback(&sandbox, &dispatched).unwrap());

    let mut invalid = dispatched;
    invalid.insert("op_revive_dispatch", Bson::Int32(1));
    invalid.insert("op_runtime_transition_permit", Bson::Null);
    let dispatch_error = bson::deserialize_from_bson::<super::super::ReviveBatchDispatch>(
        Bson::Int32(1),
    )
    .unwrap_err()
    .to_string();
    assert!(matches!(
        settled_loss_rollback(&sandbox, &invalid),
        Err(SandboxStoreError::Corrupt(message)) if message == dispatch_error
    ));
    invalid.insert("op_revive_rollback_sha256", Bson::Int32(1));
    assert!(!settled_loss_rollback(&sandbox, &invalid).unwrap());
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn stopped_revive_source_requires_current_unlaunched_admission() {
    use crate::sandbox::worker::fenced_timeout::{
        Confirmed, QuiescenceTarget, RollbackCause, TimeoutPersistence,
    };
    use layer2_core::sandbox::lifecycle::OpExecPhase;
    use mongodb::bson::{doc, Bson};

    let (client, name, store) = database().await;
    let at = layer2_core::now_rfc3339();
    let target = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
    let (sandbox, _) = store.admit_retained_reopen_slots(&at, &target, None).await;
    let mut ctx = store
        .read_admitted_sandbox_operation(
            &sandbox.id,
            layer2_core::sandbox_shard_id(sandbox.id.as_str()),
        )
        .await
        .unwrap()
        .unwrap();
    let observed = store
        .read_revive_unlaunched_source(&ctx)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        observed.retained_runtime_binding(),
        sandbox.retained_runtime_binding()
    );
    assert_eq!(
        observed.retained_home_recovery(),
        sandbox.retained_home_recovery()
    );
    for stale in [
        {
            let mut stale = ctx.clone();
            stale.attempt += 1;
            stale
        },
        {
            let mut stale = ctx.clone();
            stale.owner_epoch += 1;
            stale
        },
        {
            let mut stale = ctx.clone();
            stale.lease.op_fence += 1;
            stale
        },
        {
            let mut stale = ctx.clone();
            stale.lease.phase = OpExecPhase::FencingRollback;
            stale
        },
    ] {
        assert_eq!(
            store.read_revive_unlaunched_source(&stale).await.unwrap(),
            None
        );
    }
    let filter = doc! {"_id": sandbox.id.as_str()};
    let mut changed = ctx.clone();
    let QuiescenceTarget::Allocation { claim: Some(claim), .. } = &mut changed.quiescence_target
    else {
        panic!("Revive must retain the native claim");
    };
    claim.resource_version.push_str("-changed");
    store
        .sandboxes
        .update_one(
            filter.clone(),
            doc! {"$set": {"op_quiescence_target": bson::serialize_to_bson(&changed.quiescence_target).unwrap()}},
        )
        .await
        .unwrap();
    assert_eq!(
        store.read_revive_unlaunched_source(&changed).await,
        Err(SandboxStoreError::Conflict),
    );
    store
        .sandboxes
        .update_one(
            filter.clone(),
            doc! {"$set": {"op_quiescence_target": bson::serialize_to_bson(&ctx.quiescence_target).unwrap()}},
        )
        .await
        .unwrap();
    for field in [
        "op_runtime_transition_permit",
        "op_revive_dispatch",
        "op_revive_rollback_suspend_permit",
    ] {
        store
            .sandboxes
            .update_one(filter.clone(), doc! {"$set": {field: Bson::Null}})
            .await
            .unwrap();
        assert_eq!(
            store.read_revive_unlaunched_source(&ctx).await.unwrap(),
            None
        );
        store
            .sandboxes
            .update_one(filter.clone(), doc! {"$unset": {field: ""}})
            .await
            .unwrap();
        assert!(store
            .read_revive_unlaunched_source(&ctx)
            .await
            .unwrap()
            .is_some());
    }
    assert_eq!(
        store
            .sandbox_phases("reviving")
            .mark_fencing_rollback(&ctx, Some(RollbackCause::EffectRefused))
            .await
            .unwrap(),
        Confirmed::Applied(RollbackCause::EffectRefused)
    );
    assert_eq!(
        store.read_revive_unlaunched_source(&ctx).await.unwrap(),
        None
    );
    ctx.lease.phase = OpExecPhase::FencingRollback;
    assert!(store
        .read_revive_unlaunched_source(&ctx)
        .await
        .unwrap()
        .is_some());
    store
        .sandboxes
        .update_one(
            filter.clone(),
            doc! {"$set": {"op_runtime_transition_permit": Bson::Null}},
        )
        .await
        .unwrap();
    assert_eq!(
        store.read_revive_unlaunched_source(&ctx).await.unwrap(),
        None
    );
    store.sandboxes.update_one(filter, doc! {"$unset": {"op_runtime_transition_permit": ""}, "$set": {"op_lease.lease_until_ms": 0_i64}}).await.unwrap();
    assert_eq!(
        store.read_revive_unlaunched_source(&ctx).await.unwrap(),
        None
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retained_runtime_transition_stages_only_in_the_scope_that_owns_the_session() {
    use layer2_core::sandbox::RetainedRuntimeTransitionRequest;
    use layer3_adapter::RetainedStartupPolicyPredecessor;

    let (client, name, store) = database().await;
    let current = store
        .seed_retained_paused_sandbox("sbx_retained_scope")
        .await;
    let attachment = current
        .lifecycle
        .home
        .as_ref()
        .unwrap()
        .attachment()
        .unwrap();
    let image = current
        .retained_runtime_binding()
        .unwrap()
        .runtime_version
        .clone();
    let request = RetainedRuntimeTransitionRequest {
        sandbox_id: current.id.clone(),
        owner: current.owner.clone(),
        expected_revision: current.revision,
        grant_id: "scope-fixture-grant".into(),
        policy_revision: 1,
        predecessor: RetainedStartupPolicyPredecessor {
            uid: attachment
                .receipt
                .native_authority
                .as_ref()
                .unwrap()
                .sandbox_uid
                .clone(),
            resource_version: "1".into(),
            request_sha256: "a".repeat(64),
            home_identity: attachment.identity().unwrap(),
            image: image.clone(),
            generation: current.lifecycle.runtime_generation_high_water,
            journal_recovery: false,
        },
        target_image: image.clone(),
        target_config_digest: format!("sha256:{}", "b".repeat(64)),
        journal_recovery: true,
    };
    let mut session = client.start_session().await.unwrap();
    let mut scope = TransactionScope::start(&mut session).await.unwrap();
    let now = store
        .sandbox_phases("paused")
        .server_time_ms()
        .await
        .unwrap();
    let lease = ActiveOpLease::successor(
        current.operation_lease(),
        "scope-fixture-revive".into(),
        MajorOpKind::ReviveSandbox,
        "fixture-member".into(),
        now,
    )
    .unwrap();
    let mut next = current.clone();
    let transition = next
        .begin_retained_runtime_transition(request, &[], layer2_core::now_rfc3339(), lease.clone())
        .unwrap();
    scope
        .stage_retained_runtime_transition(&store, &current, &next, &lease, 1)
        .await
        .unwrap();
    let row = scope
        .find_one(&store.sandboxes, doc! { "_id": current.id.as_str() })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(read_sandbox(&row).unwrap(), next);
    assert_eq!(row.get_str("runtime_image").unwrap(), image);
    assert_eq!(
        row.get_i64("runtime_generation").unwrap(),
        i64::try_from(transition.successor_generation).unwrap(),
    );
    let event = scope
        .find_one(
            &store.sandbox_events,
            doc! { "_id": sandbox_events::event_id(&current.id, 1) },
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        sandbox_events::read_event(&event).unwrap().kind,
        SandboxEventKind::StatusChanged {
            from: SandboxStatus::Paused,
            to: SandboxStatus::Reviving,
        }
    );
    assert_eq!(
        store.get_sandbox(&current.id).await.unwrap(),
        Some(current.clone())
    );
    scope.release().abort_guarded().await.unwrap();
    assert!(store
        .sandbox_events(&current.id, 0, 10)
        .await
        .unwrap()
        .is_empty());
    assert_eq!(store.get_sandbox(&current.id).await.unwrap(), Some(current));
    client.database(&name).drop().await.unwrap();
}

impl MongoSandboxStore {
    pub(crate) async fn seed_prepaid_pause_fixture(&self) -> (Sandbox, Vec<Agent>) {
        let (parent, mut agents) = active_pause_fixture(self, "prepaid_funding").await;
        let mut working = ready_agent(&parent, "agt_prepaid_funding_working");
        working.status = AgentStatus::Working;
        working.work = AgentWorkState::settled(parent.updated_at.clone());
        self.insert_retained_history_fixture(&mut working, &parent.updated_at)
            .await;
        agents.push(working);
        (parent, agents)
    }
}

#[test]
fn lifecycle_command_receipt_requires_an_exact_bson_string() {
    let receipt = LifecycleCommandReceipt {
        event: SandboxEvent {
            sandbox_id: layer2_core::SandboxId::generate(),
            seq: 1,
            appended_at: "2026-09-05T00:01:00Z".into(),
            kind: SandboxEventKind::StatusChanged {
                from: SandboxStatus::Active,
                to: SandboxStatus::Pausing,
            },
        },
        digest: "expected-digest".into(),
    };
    let row = sandbox_events::event_document(&receipt.event).unwrap();
    for (value, matches) in [
        (Some(Bson::from("expected-digest")), true),
        (
            Some(Bson::Array(vec![Bson::from("expected-digest")])),
            false,
        ),
        (None, false),
        (Some(Bson::from("different-digest")), false),
    ] {
        let mut candidate = row.clone();
        if let Some(value) = value {
            candidate.insert("lifecycle_command_receipt", value);
        }
        assert_eq!(
            sandbox_events::read_event(&candidate).unwrap(),
            receipt.event
        );
        assert_eq!(receipt.matches_digest(&candidate), matches);
    }
}

#[test]
fn paused_agent_successor_uses_only_valid_persisted_fences() {
    let pause = ActiveOpLease::successor(
        None,
        "pause".into(),
        MajorOpKind::PauseSandbox,
        "member".into(),
        1_000,
    )
    .unwrap();
    let mut prior = ActiveOpLease::successor(
        None,
        "start".into(),
        MajorOpKind::StartAgent,
        "member".into(),
        1_000,
    )
    .unwrap();
    prior.op_fence = 17;
    for (row, expected) in [
        (doc! {}, 1),
        (doc! { "op_lease": Bson::Null }, 1),
        (doc! { "op_lease": { "op_fence": 17_i32 } }, 18),
        (
            doc! { "op_lease": bson::serialize_to_document(&prior).unwrap() },
            18,
        ),
    ] {
        let next = paused_agent_successor(&row, &pause).unwrap();
        assert_eq!(next.op_fence, expected);
        assert_eq!(next.deadline_at_ms, pause.deadline_at_ms);
        assert_eq!(next.op_id, pause.op_id);
    }
    for envelope in [
        doc! { "op_fence": 0_i64 },
        doc! { "op_fence": -1_i64 },
        doc! { "op_fence": "17" },
        doc! { "op_fence": 17_i64, "op_id": "incomplete" },
        doc! { "op_fence": i64::MAX },
    ] {
        assert!(paused_agent_successor(&doc! { "op_lease": envelope }, &pause).is_err());
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn quiet_pause_and_image_update_use_validated_agent_settlement() {
    use crate::store::sandbox_transactions::atomic_update::ActiveImageUpdate;

    let (client, name, store) = database().await;
    for (suffix, image_update) in [("quiet_pause", false), ("quiet_image_update", true)] {
        let (parent, agents) = active_pause_fixture(&store, suffix).await;
        let fence_only = doc! { "_id": agents[0].id.as_str() };
        store
            .agents
            .update_one(
                fence_only,
                doc! { "$set": { "op_lease": { "op_fence": 17_i64 } } },
            )
            .await
            .unwrap();

        let now = store
            .sandbox_phases("active")
            .server_time_ms()
            .await
            .unwrap();
        let mut prior = ActiveOpLease::successor(
            None,
            "prior-agent-start".into(),
            MajorOpKind::StartAgent,
            "fixture-member".into(),
            now,
        )
        .unwrap();
        prior.op_fence = 17;
        let encoded = bson::serialize_to_document(&prior).unwrap();
        let full = doc! { "_id": agents[1].id.as_str() };
        store
            .agents
            .update_one(full.clone(), doc! { "$set": { "op_lease": encoded } })
            .await
            .unwrap();

        for (witness, accepted) in [
            (None, false),
            (Some(("foreign-agent-start", 17_i64)), false),
            (Some(("prior-agent-start", 16_i64)), false),
            (Some(("prior-agent-start", 17_i64)), true),
        ] {
            if let Some((operation_id, fence)) = witness {
                store
                    .agents
                    .update_one(
                        full.clone(),
                        doc! { "$set": { "agent_settled_operation": {
                            "operation_id": operation_id,
                            "op_fence": fence,
                        } } },
                    )
                    .await
                    .unwrap();
            }
            let at = layer2_core::now_rfc3339();
            let admitted_at_ms = store
                .sandbox_phases("active")
                .server_time_ms()
                .await
                .unwrap();
            let mut session = client.start_session().await.unwrap();
            let scope = TransactionScope::start(&mut session).await.unwrap();
            let next = if image_update {
                let target = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
                store
                    .stage_active_image_update_with_agents(
                        scope,
                        &parent,
                        ActiveImageUpdate {
                            request_id: "quiet-update-request",
                            operation_id: "quiet-update-operation",
                            target_image: &target,
                            owner_member: "fixture-member",
                            owner_epoch: 1,
                            admitted_at_ms,
                            at: &at,
                        },
                    )
                    .await
                    .map(|(_, sandbox, _, _)| sandbox)
            } else {
                store
                    .stage_retained_pause_with_agents_at(
                        scope,
                        &parent,
                        RetainedPause {
                            operation_id: "quiet-pause-operation",
                            owner_member: "fixture-member",
                            owner_epoch: 1,
                            at: &at,
                            cause: RetainedPauseCause::SpendStop,
                            notice: None,
                        },
                        Some(admitted_at_ms),
                    )
                    .await
                    .map(|(_, sandbox, _)| sandbox)
            };
            if accepted {
                let next = next.unwrap();
                let lease = next.in_flight_operation().unwrap();
                assert_eq!(
                    lease.lease_until_ms,
                    admitted_at_ms
                        + i64::try_from(ActiveOpLease::LEASE_DURATION.as_millis()).unwrap()
                );
                assert_eq!(
                    lease.op_kind,
                    if image_update {
                        MajorOpKind::UpdateSandboxImage
                    } else {
                        MajorOpKind::PauseSandbox
                    }
                );
                for agent in &agents {
                    let row = store
                        .agents
                        .find_one(doc! { "_id": agent.id.as_str() })
                        .session(&mut session)
                        .await
                        .unwrap()
                        .unwrap();
                    let parked = read_agent(&row).unwrap();
                    assert_eq!(parked.status, AgentStatus::Paused);
                    assert_eq!(
                        parked.conversation.last_seq,
                        agent.conversation.last_seq + 1
                    );
                    assert_eq!(parked.operation_fence(), 18);
                    assert_eq!(parked.operation_lease().unwrap().op_id, lease.op_id);
                }
            } else {
                assert!(matches!(
                    next,
                    Err(ApplyError::Domain(SandboxStoreError::Conflict))
                ));
            }
            session.abort_guarded().await.unwrap();
            assert_eq!(
                store.get_sandbox(&parent.id).await.unwrap(),
                Some(parent.clone())
            );
            assert!(store
                .sandbox_events(&parent.id, 0, 10)
                .await
                .unwrap()
                .is_empty());
        }
    }
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retained_pause_command_parks_settled_ready_agents_in_both_log_formats() {
    let (client, name, store) = database().await;
    store.install_sandbox_admission_routing_fixture().unwrap();
    let (parent, mut children) = active_pause_fixture(&store, "pause_command").await;
    let mut legacy = ready_agent(&parent, "agt_pause_command_legacy");
    legacy.work = AgentWorkState::settled(parent.updated_at.clone());
    store
        .insert_retained_history_fixture(&mut legacy, &parent.updated_at)
        .await;
    children.push(legacy);

    for (index, agent) in children.iter().enumerate() {
        let row = store
            .agents
            .find_one(doc! { "_id": agent.id.as_str() })
            .await
            .unwrap()
            .unwrap();
        assert_eq!(read_format(&row).unwrap().is_some(), index < 2);
        store
            .agents
            .update_one(
                doc! { "_id": agent.id.as_str() },
                doc! { "$set": { "op_lease": { "op_fence": 17_i64 } } },
            )
            .await
            .unwrap();
    }
    let command = SandboxLifecycleCommand::pause(
        parent.id.clone(),
        parent.owner.clone(),
        parent.updated_at.clone(),
        None,
    );
    let SandboxLifecycleCommandResult::Accepted(first) = store
        .schedule_sandbox_lifecycle(command.clone())
        .await
        .unwrap()
    else {
        panic!("owner Pause was refused");
    };
    assert_eq!(
        first.disposition,
        SandboxLifecycleCommandDisposition::Scheduled
    );
    assert_eq!(first.sandbox.status, SandboxStatus::Pausing);
    assert_eq!(first.sandbox.revision, parent.revision + 1);
    assert_eq!(
        store.get_sandbox(&parent.id).await.unwrap(),
        Some(first.sandbox.clone())
    );
    assert_eq!(
        store.schedule_sandbox_lifecycle(command).await.unwrap(),
        SandboxLifecycleCommandResult::Accepted(SandboxLifecycleCommandOutcome {
            sandbox: first.sandbox.clone(),
            disposition: SandboxLifecycleCommandDisposition::AlreadyScheduled,
        }),
    );
    let row = store
        .sandboxes
        .find_one(doc! { "_id": parent.id.as_str() })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.get_str("op_pause_cause").unwrap(), "manual");
    let events = store.sandbox_events(&parent.id, 0, 10).await.unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(
        events[0].kind,
        SandboxEventKind::StatusChanged {
            from: SandboxStatus::Active,
            to: SandboxStatus::Pausing,
        }
    );
    for agent in children {
        let row = store
            .agents
            .find_one(doc! { "_id": agent.id.as_str() })
            .await
            .unwrap()
            .unwrap();
        let child = read_agent(&row).unwrap();
        assert_eq!(child.status, AgentStatus::Paused);
        assert_eq!(child.revision, agent.revision + 1);
        let lease = child.operation_lease().unwrap();
        assert_eq!(lease.op_fence, 18);
        assert_eq!(lease.op_id, first.sandbox.operation_lease().unwrap().op_id);
        let tail = store
            .agent_log(&agent.id, agent.conversation.last_seq, 10)
            .await
            .unwrap();
        assert_eq!(tail.len(), 1);
        assert_eq!(
            tail[0].kind,
            AgentLogKind::StatusChanged {
                from: AgentStatus::Ready,
                to: AgentStatus::Paused,
            }
        );
    }
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn revive_receiver_readback_requires_current_attempt_and_resume_permit() {
    super::super::dispatch::verify_revive_receiver_readback().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn revive_resume_replay_qualifies_the_persisted_permit() {
    let (client, name, store) = database().await;
    let at = layer2_core::now_rfc3339();
    let target = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
    let (sandbox, _) = store.admit_retained_reopen_slots(&at, &target, None).await;
    let ctx = store
        .read_admitted_sandbox_operation(
            &sandbox.id,
            layer2_core::sandbox_shard_id(sandbox.id.as_str()),
        )
        .await
        .unwrap()
        .unwrap();
    verify_provider_permit_readback(
        &store,
        &sandbox,
        &ctx,
        layer3_adapter::RuntimeTransitionAction::Resume,
    )
    .await;
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn pause_suspend_replay_qualifies_the_persisted_permit() {
    let (client, name, store) = database().await;
    let (active, ctx, _, _) = store.admit_retained_pause_fixture().await;
    let pausing = store.get_sandbox(&active.id).await.unwrap().unwrap();
    verify_provider_permit_readback(
        &store,
        &pausing,
        &ctx,
        layer3_adapter::RuntimeTransitionAction::Suspend,
    )
    .await;
    client.database(&name).drop().await.unwrap();
}

async fn verify_provider_permit_readback(
    store: &MongoSandboxStore,
    sandbox: &Sandbox,
    ctx: &crate::sandbox::worker::fenced_timeout::OperationContext,
    action: layer3_adapter::RuntimeTransitionAction,
) {
    use crate::sandbox::worker::fenced_timeout::{
        Confirmed, QuiescenceTarget, RollbackCause, TimeoutPersistence,
    };
    use layer2_core::sandbox::lifecycle::OpExecPhase;
    use layer3_adapter::{RuntimeHandle, RuntimeTransitionAction, RuntimeTransitionPermit};
    use mongodb::bson::{self, doc, Bson};

    async fn read(
        store: &MongoSandboxStore,
        ctx: &crate::sandbox::worker::fenced_timeout::OperationContext,
        action: RuntimeTransitionAction,
    ) -> Result<Option<RuntimeTransitionPermit>, SandboxStoreError> {
        match action {
            RuntimeTransitionAction::Resume => store.read_revive_resume_replay(ctx).await,
            RuntimeTransitionAction::Suspend => store.read_pause_suspend_replay(ctx).await,
        }
    }

    let source = sandbox.retained_runtime_binding().unwrap();
    let native = sandbox
        .lifecycle
        .home
        .as_ref()
        .unwrap()
        .receipt
        .as_ref()
        .unwrap()
        .native_authority
        .as_ref()
        .unwrap();
    let effect = match action {
        RuntimeTransitionAction::Resume => "revive.resume",
        RuntimeTransitionAction::Suspend => "pause.suspend",
    };
    let permit = RuntimeTransitionPermit {
        runtime: RuntimeHandle(source.runtime_id.clone()),
        generation: source.provision_generation.unwrap(),
        controller_uid: native.sandbox_uid.clone(),
        resource_version: "original-version".into(),
        operation_id: ctx.keys().supervisor_operation_key(effect).to_string(),
        action,
    };
    assert_eq!(read(store, ctx, action).await.unwrap(), None);
    assert_eq!(
        store
            .retained_transition_permit(ctx, sandbox, Some(&permit))
            .await
            .unwrap(),
        Confirmed::Applied(Some(permit.clone()))
    );
    assert_eq!(
        read(store, ctx, action).await.unwrap(),
        Some(permit.clone())
    );
    for stale in [
        {
            let mut stale = ctx.clone();
            stale.attempt += 1;
            stale
        },
        {
            let mut stale = ctx.clone();
            stale.owner_epoch += 1;
            stale
        },
        {
            let mut stale = ctx.clone();
            stale.lease.op_fence += 1;
            stale
        },
        {
            let mut stale = ctx.clone();
            stale.lease.owner_member.push_str("-stale");
            stale
        },
        {
            let mut stale = ctx.clone();
            stale.runtime_generation += 1;
            stale
        },
        {
            let mut stale = ctx.clone();
            stale.lease.phase = OpExecPhase::FencingRollback;
            stale
        },
    ] {
        assert_eq!(read(store, &stale, action).await.unwrap(), None);
    }
    let filter = doc! {"_id": sandbox.id.as_str()};
    if action == RuntimeTransitionAction::Suspend {
        let mut changed = ctx.clone();
        let QuiescenceTarget::RetainedRuntime { boot_id, .. } = &mut changed.quiescence_target
        else {
            panic!("Pause must retain the source boot");
        };
        boot_id.push_str("-changed");
        for (target, expected) in [
            (&changed, Err(SandboxStoreError::Conflict)),
            (ctx, Ok(Some(permit.clone()))),
        ] {
            let encoded = bson::serialize_to_bson(&target.quiescence_target).unwrap();
            store
                .sandboxes
                .update_one(
                    filter.clone(),
                    doc! {"$set": {"op_quiescence_target": encoded}},
                )
                .await
                .unwrap();
            assert_eq!(read(store, target, action).await, expected);
        }
    }
    let original = bson::serialize_to_bson(&permit).unwrap();
    let opposite = match action {
        RuntimeTransitionAction::Resume => "suspend",
        RuntimeTransitionAction::Suspend => "resume",
    };
    for (field, invalid) in [
        ("action", Bson::from(opposite)),
        ("operation_id", Bson::from("other-operation")),
        ("controller_uid", Bson::from("other-controller")),
        ("resource_version", Bson::from("")),
        ("generation", Bson::Int64(0)),
    ] {
        let mut changed = original.as_document().unwrap().clone();
        changed.insert(field, invalid);
        store
            .sandboxes
            .update_one(
                filter.clone(),
                doc! {"$set": {"op_runtime_transition_permit": changed}},
            )
            .await
            .unwrap();
        assert_eq!(
            read(store, ctx, action).await,
            Err(SandboxStoreError::Conflict),
            "{field}"
        );
    }
    store
        .sandboxes
        .update_one(
            filter.clone(),
            doc! {"$set": {"op_runtime_transition_permit": &original}},
        )
        .await
        .unwrap();
    assert_eq!(
        read(store, ctx, action).await.unwrap(),
        Some(permit.clone())
    );
    assert_eq!(
        store
            .sandbox_phases(sandbox.status.as_str())
            .mark_fencing_rollback(ctx, Some(RollbackCause::EffectRefused))
            .await
            .unwrap(),
        Confirmed::Applied(RollbackCause::EffectRefused)
    );
    assert_eq!(read(store, ctx, action).await.unwrap(), None);
    let mut rollback = ctx.clone();
    rollback.lease.phase = OpExecPhase::FencingRollback;
    assert_eq!(
        read(store, &rollback, action).await.unwrap(),
        Some(permit.clone())
    );
    if action == RuntimeTransitionAction::Resume {
        let sandbox = &store.get_sandbox(&sandbox.id).await.unwrap().unwrap();
        let suspend = RuntimeTransitionPermit {
            operation_id: rollback
                .keys()
                .supervisor_operation_key("revive.rollback_suspend")
                .to_string(),
            action: RuntimeTransitionAction::Suspend,
            generation: rollback.runtime_generation,
            resource_version: "before-status-change".into(),
            ..permit.clone()
        };
        assert_eq!(
            store
                .retained_revive_rollback_permit(&rollback, sandbox, Some(&suspend))
                .await
                .unwrap(),
            Confirmed::Applied(Some(suspend.clone()))
        );
        let observed = RuntimeTransitionPermit {
            resource_version: "after-status-change".into(),
            ..suspend.clone()
        };
        let foreign = RuntimeTransitionPermit {
            controller_uid: "replacement-controller".into(),
            ..observed.clone()
        };
        assert_eq!(
            store
                .retained_revive_rollback_permit(&rollback, sandbox, Some(&foreign))
                .await,
            Err(SandboxStoreError::Conflict)
        );
        let mut stale = rollback.clone();
        stale.lease.op_fence += 1;
        assert!(matches!(
            store
                .retained_revive_rollback_permit(&stale, sandbox, Some(&observed))
                .await
                .unwrap(),
            Confirmed::StaleFence | Confirmed::Superseded
        ));
        assert_eq!(
            store
                .retained_revive_rollback_permit(&rollback, sandbox, None)
                .await
                .unwrap(),
            Confirmed::Replayed(Some(suspend))
        );
        assert_eq!(
            store
                .retained_revive_rollback_permit(&rollback, sandbox, Some(&observed))
                .await
                .unwrap(),
            Confirmed::Applied(Some(observed.clone()))
        );
        assert_eq!(
            store
                .retained_revive_rollback_permit(&rollback, sandbox, Some(&observed))
                .await
                .unwrap(),
            Confirmed::Replayed(Some(observed))
        );
        assert_eq!(read(store, &rollback, action).await.unwrap(), Some(permit));
    }
    store
        .sandboxes
        .update_one(filter, doc! {"$set": {"op_lease.lease_until_ms": 0_i64}})
        .await
        .unwrap();
    assert_eq!(read(store, &rollback, action).await.unwrap(), None);
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn paused_revive_scan_reads_in_id_order_and_refuses_overflow_before_decode() {
    use crate::store::agents::agent_document;
    use crate::store::sandbox_maintenance::mongo_integration_tests::active_sandbox;
    use crate::store::sandbox_mongo::start_transaction;
    use crate::store::transaction_terminal::GuardedTerminal as _;
    use layer2_core::sandbox::store::MAX_SANDBOX_LIFECYCLE_AGENTS;
    use mongodb::bson::doc;

    let (client, name, store) = database().await;
    let sandbox = active_sandbox("sbx_paused_capture");
    let expected: Vec<_> = (0..MAX_SANDBOX_LIFECYCLE_AGENTS)
        .map(|index| format!("agt_paused_capture_{index:03}"))
        .collect();
    let rows: Vec<_> = expected
        .iter()
        .rev()
        .map(|id| {
            let mut agent = ready_agent(&sandbox, id);
            agent.status = AgentStatus::Paused;
            agent_document(&agent).unwrap()
        })
        .collect();
    store.agents.insert_many(rows).await.unwrap();

    let mut session = client.start_session().await.unwrap();
    start_transaction(&mut session).await.unwrap();
    let captured = store
        .read_paused_revive_agents(&sandbox, &mut session)
        .await
        .unwrap();
    let captured_ids: Vec<_> = captured.iter().map(|agent| agent.id.as_str()).collect();
    let expected_ids: Vec<_> = expected.iter().map(String::as_str).collect();
    assert_eq!(captured_ids, expected_ids);
    session.abort_guarded().await.unwrap();

    store
        .agents
        .insert_one(doc! {
            "_id": "agt_paused_capture_extra",
            "sandbox_id": sandbox.id.as_str(),
            "status": "paused",
        })
        .await
        .unwrap();
    start_transaction(&mut session).await.unwrap();
    assert!(matches!(
        store.read_paused_revive_agents(&sandbox, &mut session).await,
        Err(ApplyError::Domain(SandboxStoreError::Corrupt(message)))
            if message == "too many Agents for retained Revive"
    ));
    session.abort_guarded().await.unwrap();

    store
        .agents
        .update_one(
            doc! {"_id": "agt_paused_capture_000"},
            doc! {"$unset": {"record": ""}},
        )
        .await
        .unwrap();
    start_transaction(&mut session).await.unwrap();
    assert!(matches!(
        store.read_paused_revive_agents(&sandbox, &mut session).await,
        Err(ApplyError::Domain(SandboxStoreError::Corrupt(message)))
            if message == "Agent record missing"
    ));
    session.abort_guarded().await.unwrap();
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retained_agent_page_detects_valid_and_mixed_bson_overflow_in_scope() {
    use crate::store::agent_log_segments::transaction_scope::TransactionScope;
    use crate::store::agents::agent_document;
    use crate::store::sandbox_maintenance::mongo_integration_tests::active_sandbox;
    use crate::store::transaction_terminal::GuardedTerminal as _;
    use layer2_core::sandbox::store::MAX_SANDBOX_LIFECYCLE_AGENTS;
    use mongodb::bson::{doc, oid::ObjectId, Bson};

    let (client, name, store) = database().await;
    let sandbox = active_sandbox("sbx_retained_page");
    let make_row = |index| {
        agent_document(&ready_agent(
            &sandbox,
            &format!("agt_retained_page_{index:03}"),
        ))
        .unwrap()
    };
    let expected: Vec<_> = (0..MAX_SANDBOX_LIFECYCLE_AGENTS).map(make_row).collect();
    let filter = doc! {"sandbox_id": sandbox.id.as_str(), "status": "ready"};
    let mut session = client.start_session().await.unwrap();
    let mut malformed = make_row(0);
    malformed.insert("_id", Bson::Int32(42));
    store.agents.insert_one(malformed).await.unwrap();
    let mut scope = TransactionScope::start(&mut session).await.unwrap();
    assert!(matches!(
        store.try_retained_agents_in_scope(&mut scope, filter.clone()).await,
        Err(ApplyError::Domain(SandboxStoreError::Corrupt(_)))
    ));
    scope.release().abort_guarded().await.unwrap();
    assert_eq!(
        store.agents.delete_one(doc! {"_id": 42}).await.unwrap().deleted_count,
        1,
    );
    store.agents.insert_many(expected.clone()).await.unwrap();
    let mut scope = TransactionScope::start(&mut session).await.unwrap();
    assert_eq!(
        store
            .retained_agents_in_scope(&mut scope, filter.clone())
            .await
            .unwrap(),
        expected
    );
    scope.release().abort_guarded().await.unwrap();

    for overflow_id in [
        Bson::String("agt_retained_page_overflow".into()),
        Bson::ObjectId(ObjectId::new()),
        Bson::Int32(42),
    ] {
        let mut extra = make_row(MAX_SANDBOX_LIFECYCLE_AGENTS);
        extra.insert("_id", overflow_id.clone());
        store.agents.insert_one(extra).await.unwrap();
        let mut scope = TransactionScope::start(&mut session).await.unwrap();
        let outcome = store
            .try_retained_agents_in_scope(&mut scope, filter.clone())
            .await;
        match overflow_id {
            Bson::String(_) => assert!(matches!(outcome, Ok(None))),
            _ => assert!(matches!(
                outcome,
                Err(ApplyError::Domain(SandboxStoreError::Corrupt(_)))
            )),
        }
        assert!(matches!(
            store
                .retained_agents_in_scope(&mut scope, filter.clone())
                .await,
            Err(ApplyError::Domain(SandboxStoreError::Corrupt(_)))
        ));
        scope.release().abort_guarded().await.unwrap();
        assert_eq!(
            store
                .agents
                .delete_one(doc! {"_id": overflow_id})
                .await
                .unwrap()
                .deleted_count,
            1
        );
    }
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retained_revive_attachment_detach_refuses_stale_child_fence() {
    super::super::agents::retained_attachment::verify_retained_attachment_guard().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn revive_checks_current_credit_before_resuming_with_the_stored_permit() {
    use crate::sandbox::worker::fenced_timeout::Confirmed;
    use crate::store::sandbox_mongo::runtime_credit_fixture::FreshRuntimeStanding;
    use cma_core_store::credit_standing::CreditAdmission;
    use layer2_core::sandbox::lifecycle::OpExecPhase;
    use layer3_adapter::{RuntimeHandle, RuntimeTransitionAction, RuntimeTransitionPermit};
    use std::sync::Arc;

    let (client, name, store) = database().await;
    let at = layer2_core::now_rfc3339();
    let target = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
    let (sandbox, _) = store.admit_retained_reopen_slots(&at, &target, None).await;
    let ctx = store
        .read_admitted_sandbox_operation(
            &sandbox.id,
            layer2_core::sandbox_shard_id(sandbox.id.as_str()),
        )
        .await
        .unwrap()
        .unwrap();
    let source = sandbox.retained_runtime_binding().unwrap();
    let native = sandbox.lifecycle.home.as_ref().unwrap().receipt.as_ref().unwrap()
        .native_authority.as_ref().unwrap();
    let permit = RuntimeTransitionPermit {
        runtime: RuntimeHandle(source.runtime_id.clone()),
        generation: source.provision_generation.unwrap(),
        controller_uid: native.sandbox_uid.clone(),
        resource_version: "original-version".into(),
        operation_id: ctx.keys().supervisor_operation_key("revive.resume").to_string(),
        action: RuntimeTransitionAction::Resume,
    };
    assert_eq!(
        store.retained_transition_permit(&ctx, &sandbox, Some(&permit)).await.unwrap(),
        Confirmed::Applied(Some(permit.clone())),
    );
    let standing = Arc::new(FreshRuntimeStanding::new(CreditAdmission::Allowed));
    store.install_credit_standing(standing.clone()).unwrap();
    let reader_calls = || standing.calls().iter().filter(|(call, _)| *call == "session").count();

    assert_eq!(store.check_retained_revive_start(&ctx, &sandbox, &permit).await, Ok(()));
    standing.set(CreditAdmission::Restricted);
    assert_eq!(
        store.check_retained_revive_start(&ctx, &sandbox, &permit).await,
        Err(SandboxStoreError::CreditRestricted),
    );
    standing.set(CreditAdmission::Unavailable);
    assert!(matches!(
        store.check_retained_revive_start(&ctx, &sandbox, &permit).await,
        Err(SandboxStoreError::Unavailable(_))
    ));
    assert_eq!(
        standing.calls(),
        ["preflight", "session"].into_iter().cycle().take(6)
            .map(|call| (call, sandbox.owner.clone())).collect::<Vec<_>>(),
    );

    standing.set(CreditAdmission::Allowed);
    let different = RuntimeTransitionPermit { resource_version: "other-version".into(), ..permit.clone() };
    let mut stale = ctx.clone();
    stale.lease.op_fence += 1;
    let mut rollback = ctx.clone();
    rollback.lease.phase = OpExecPhase::FencingRollback;
    for (claim, sent) in [(&ctx, &different), (&stale, &permit), (&rollback, &permit)] {
        assert_eq!(
            store.check_retained_revive_start(claim, &sandbox, sent).await,
            Err(SandboxStoreError::Conflict),
        );
    }
    let mut wrong_payer = sandbox.clone();
    wrong_payer.owner = layer2_core::SubjectId::new("different-owner");
    assert_eq!(
        store.check_retained_revive_start(&ctx, &wrong_payer, &permit).await,
        Err(SandboxStoreError::Conflict),
    );
    assert_eq!(standing.calls().last(), Some(&("preflight", wrong_payer.owner)));
    let filter = doc! { "_id": sandbox.id.as_str() };
    let original_target = store.sandboxes.find_one(filter.clone()).await.unwrap().unwrap()
        .get("op_quiescence_target").unwrap().clone();
    store.sandboxes.update_one(
        filter.clone(), doc! { "$set": { "op_quiescence_target": [original_target.clone()] } }
    ).await.unwrap();
    assert_eq!(
        store.check_retained_revive_start(&ctx, &sandbox, &permit).await,
        Err(SandboxStoreError::Conflict),
    );
    store.sandboxes.update_one(
        filter.clone(), doc! { "$set": { "op_quiescence_target": original_target } }
    ).await.unwrap();
    for field in ["op_revive_dispatch", "op_revive_rollback_suspend_permit"] {
        store.sandboxes.update_one(filter.clone(), doc! { "$set": { (field): Bson::Null } })
            .await.unwrap();
        assert_eq!(
            store.check_retained_revive_start(&ctx, &sandbox, &permit).await,
            Err(SandboxStoreError::Conflict),
        );
        store.sandboxes.update_one(filter.clone(), doc! { "$unset": { (field): "" } })
            .await.unwrap();
    }
    assert_eq!(reader_calls(), 3);
    assert_eq!(store.get_sandbox(&sandbox.id).await.unwrap(), Some(sandbox));
    client.database(&name).drop().await.unwrap();
}

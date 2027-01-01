use super::*;

mod maintenance;

use super::connection_recovery_cases::RetainedConnectionFixture;
use super::ledger_hold_tests::{scoped_receiver, ReceiverEffect};
use cma_core_store::agent_command_worker_store::AgentCommandWorkerStore;
use layer2_core::sandbox::agent_io::{AdmittedAgentCommand, CommandClaimRequest};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::SandboxHomeRecovery;
use layer2_core::{Authorization, Caller, Capability};
use mongodb::bson::{doc, Document};

pub(super) async fn admit_fixture_pause(
    store: &crate::store::MongoSandboxStore,
    agent: &Agent,
) -> Sandbox {
    let parent = store.get_sandbox(&agent.sandbox_id).await.unwrap().unwrap();
    assert_eq!(parent.owner, agent.owner);
    store
        .admit_parent_pause_fixture(&parent, "agent-test-pause", "fixture-member")
        .await
}

async fn retain_transition(
    fixture: &RetainedConnectionFixture,
    agent: &Agent,
    status: SandboxStatus,
    kind: MajorOpKind,
    phase: OpExecPhase,
) -> ActiveOpLease {
    let parent = fixture
        .scope
        .harness
        .store
        .get_sandbox(&agent.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let now = i64::try_from(
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_millis(),
    )
    .unwrap();
    let mut lease = ActiveOpLease::successor(
        parent.operation_lease(),
        format!("{}-reopen", agent.sandbox_id),
        kind,
        "fixture-member".into(),
        now,
    )
    .unwrap();
    lease.phase = phase;
    let mut fields = doc! {
        "status": status.as_str(),
        "record.status": status.as_str(),
        "op_lease": mongodb::bson::serialize_to_document(&lease).unwrap(),
    };
    if kind == MajorOpKind::ReviveSandbox {
        let home = parent
            .lifecycle
            .home
            .as_ref()
            .unwrap()
            .attachment()
            .unwrap();
        let recovery = SandboxHomeRecovery {
            home_identity: home.identity().unwrap(),
            source_generation: parent
                .runtime
                .as_ref()
                .unwrap()
                .provision_generation
                .unwrap(),
            resume_pause: None,
        };
        fields.insert(
            "record.lifecycle.home_recovery",
            mongodb::bson::serialize_to_document(&recovery).unwrap(),
        );
    }
    let changed = fixture
        .scope
        .database
        .collection::<Document>("sandboxes")
        .update_one(
            doc! {"_id": agent.sandbox_id.as_str(), "status": "active"},
            doc! {"$set": fields},
        )
        .await
        .unwrap();
    assert_eq!(changed.modified_count, 1);
    lease
}

async fn publish_active(fixture: &RetainedConnectionFixture, agent: &Agent, lease: &ActiveOpLease) {
    let changed = fixture
        .scope
        .database
        .collection::<Document>("sandboxes")
        .update_one(
            doc! {"_id": agent.sandbox_id.as_str(), "op_lease.op_id": &lease.op_id,
            "op_lease.op_fence": i64::try_from(lease.op_fence).unwrap()},
            doc! {
                "$set": {"status": "active", "record.status": "active"},
                "$unset": {"record.lifecycle.home_recovery": ""},
            },
        )
        .await
        .unwrap();
    assert_eq!(changed.modified_count, 1);
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn persisted_connection_retry_waits_for_revive_or_rotation_publication() {
    for (status, kind) in [
        (SandboxStatus::Reviving, MajorOpKind::ReviveSandbox),
        (SandboxStatus::Rotating, MajorOpKind::UpdateSandboxImage),
    ] {
        let (scope, receiver) = scoped_receiver().await;
        let fixture = RetainedConnectionFixture::from_scope(scope);
        let ready = fixture
            .ready_without_local_route("retained-connection-publication")
            .await;
        let harness = &fixture.scope.harness;
        let target = Harness::target(&ready);
        let fence = fixture.settled_fence(&ready.id).await;
        let operation =
            retain_transition(&fixture, &ready, status, kind, OpExecPhase::Executing).await;
        assert_eq!(fixture.reconcile().await.unwrap(), 0);
        assert_eq!(receiver.count(ReceiverEffect::Attach), 1);
        assert_eq!(harness.stored(&ready.id).await, ready);
        assert!(harness.registry.resolve(&target).is_none());
        publish_active(&fixture, &ready, &operation).await;
        assert_eq!(fixture.reconcile().await.unwrap(), 1);
        assert_eq!(harness.stored(&ready.id).await, ready);
        assert_eq!(fixture.settled_fence(&ready.id).await, fence);
        assert_eq!(receiver.count(ReceiverEffect::Open), 1);
        assert!(harness.registry.resolve(&target).is_some());
        fixture.scope.database.drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn reconciliation_does_not_publish_during_either_restore_execution_phase() {
    for (status, kind) in [
        (SandboxStatus::Reviving, MajorOpKind::ReviveSandbox),
        (SandboxStatus::Rotating, MajorOpKind::UpdateSandboxImage),
    ] {
        for phase in [OpExecPhase::Executing, OpExecPhase::FencingRollback] {
            let (scope, receiver) = scoped_receiver().await;
            let fixture = RetainedConnectionFixture::from_scope(scope);
            let ready = fixture
                .ready_without_local_route("restore-phase-recovery")
                .await;
            let harness = &fixture.scope.harness;
            let target = Harness::target(&ready);
            let lease = retain_transition(&fixture, &ready, status, kind, phase).await;
            assert_eq!(fixture.reconcile().await.unwrap(), 0);
            assert_eq!(receiver.count(ReceiverEffect::Attach), 1);
            assert!(harness.registry.resolve(&target).is_none());
            publish_active(&fixture, &ready, &lease).await;
            assert_eq!(fixture.reconcile().await.unwrap(), 1);
            assert_eq!(fixture.reconcile().await.unwrap(), 0);
            assert_eq!(harness.stored(&ready.id).await, ready);
            assert!(harness.registry.resolve(&target).is_some());
            fixture.scope.database.drop().await.unwrap();
        }
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn restored_connection_does_not_admit_unrestored_or_foreign_identity() {
    for invalid in [
        "generation",
        "conversation",
        "member",
        "phase",
        "dispatch",
        "credential",
    ] {
        let (scope, receiver) = scoped_receiver().await;
        let fixture = RetainedConnectionFixture::from_scope(scope);
        let ready = fixture
            .ready_without_local_route("invalid-retained-connection")
            .await;
        let harness = &fixture.scope.harness;
        let target = Harness::target(&ready);
        let original_fence = fixture.settled_fence(&ready.id).await;
        // Establish the exact candidate, then vary one identity or admission boundary.
        let (collection, id, changes) = match invalid {
            "generation" => (
                "agents",
                ready.id.as_str(),
                doc! {"runtime_attachment.conversation_generation": 999_i64},
            ),
            "conversation" => (
                "agents",
                ready.id.as_str(),
                doc! {"runtime_attachment.conversation_id": "different-conversation"},
            ),
            "member" => (
                "sandboxes",
                ready.sandbox_id.as_str(),
                doc! {"record.runtime.boot_id": "different-boot"},
            ),
            "phase" => {
                retain_transition(
                    &fixture,
                    &ready,
                    SandboxStatus::Reviving,
                    MajorOpKind::ReviveSandbox,
                    OpExecPhase::Executing,
                )
                .await;
                (
                    "agents",
                    ready.id.as_str(),
                    doc! {"runtime_attachment.conversation_id": target.conversation_id.clone()},
                )
            }
            "dispatch" => (
                "agents",
                ready.id.as_str(),
                doc! {"record.requested_stop_reason": "owner"},
            ),
            "credential" => (
                "agents",
                ready.id.as_str(),
                doc! {"runtime_attachment.runtime_id": "different-runtime"},
            ),
            _ => unreachable!(),
        };
        let result = fixture
            .scope
            .database
            .collection::<Document>(collection)
            .update_one(doc! {"_id": id}, doc! {"$set": changes})
            .await
            .unwrap();
        assert_eq!(result.matched_count, 1);
        assert_eq!(fixture.reconcile().await.unwrap(), 0, "{invalid}");
        assert_eq!(receiver.count(ReceiverEffect::Attach), 1, "{invalid}");
        assert!(harness.registry.resolve(&target).is_none(), "{invalid}");
        assert_eq!(fixture.settled_fence(&ready.id).await, original_fence);
        assert_eq!(receiver.count(ReceiverEffect::Open), 1);
        fixture.scope.database.drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn connection_recovery_still_waits_for_checkpoint_writer_resumption() {
    use super::connection_recovery_cases::RetainedConnectionFixture;
    use super::ledger_hold_tests::{scoped_receiver_with_home, ReceiverEffect};
    use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};

    let (scope, receiver) = scoped_receiver_with_home(true).await;
    let fixture = RetainedConnectionFixture::from_scope(scope);
    let harness = &fixture.scope.harness;
    let ready = fixture
        .ready_without_local_route("connection-during-retained-pause")
        .await;
    let target = Harness::target(&ready);
    let settled_fence = fixture.settled_fence(&ready.id).await;
    let pausing = admit_fixture_pause(&harness.store, &ready).await;
    assert_eq!(pausing.status, SandboxStatus::Pausing);
    let operation = pausing.in_flight_operation().unwrap();
    assert_eq!(operation.op_kind, MajorOpKind::PauseSandbox);
    assert_eq!(operation.phase, OpExecPhase::Executing);
    let before = harness.stored(&ready.id).await;
    assert_eq!(fixture.reconcile().await.unwrap(), 0);
    assert_eq!(receiver.count(ReceiverEffect::Attach), 1);
    assert_eq!(receiver.count(ReceiverEffect::Open), 1);
    assert_eq!(fixture.settled_fence(&ready.id).await, settled_fence);
    assert_eq!(harness.stored(&ready.id).await, before);
    assert!(harness.registry.resolve(&target).is_none());
    fixture.scope.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn native_revive_applies_saved_choices_on_first_attach() {
    let (fixture, receiver, ready) = retained_choice_reopen_fixture().await;
    receiver.track_retained_choices();
    assert_eq!(fixture.reconcile().await.unwrap(), 1);
    let received = receiver.attached_settings().pop().unwrap();
    assert!(received.reopened_before_attach);
    assert_eq!(received.model.as_deref(), Some("saved-fixture-model"));
    assert_eq!(
        received.reasoning_effort,
        layer3_adapter::ReasoningEffort::XHigh
    );
    assert_eq!(
        received.permission,
        layer3_adapter::PermissionLevel::Guarded
    );
    let row = fixture.scope.row(&ready.id).await;
    let observation = row.get_document("retained_choice_warning_v1").unwrap();
    assert_eq!(observation.get_str("warning").unwrap(), "applied");
    fixture.scope.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retained_choice_refusal_without_context_reload_is_visible() {
    use layer2_core::sandbox::RetainedChoiceWarning;
    use layer3_adapter::RetainedChoiceRestore;

    let (fixture, receiver, ready) = retained_choice_reopen_fixture().await;
    receiver.reply_to_retained_choices(RetainedChoiceRestore::ModelAndEffortRefused);
    assert_eq!(fixture.reconcile().await.unwrap(), 1);
    assert_eq!(receiver.attached_settings().len(), 1);
    let store = &fixture.scope.harness.store;
    let current = store.get_agent(&ready.id).await.unwrap().unwrap();
    assert_eq!(
        store.retained_choice_warning(&current).await.unwrap(),
        Some(RetainedChoiceWarning::ModelAndEffort)
    );
    let row = fixture.scope.row(&ready.id).await;
    let receipt = row.get_document("retained_choice_warning_v1").unwrap();
    assert_eq!(
        receipt.get_i64("agent_revision").unwrap(),
        i64::try_from(ready.revision).unwrap()
    );
    fixture.scope.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn native_revive_rejoin_uses_the_existing_attachment_choices() {
    let (fixture, receiver, ready) = retained_choice_reopen_fixture().await;
    receiver.track_retained_choices();
    assert_eq!(fixture.reconcile().await.unwrap(), 1);
    let target = Harness::target(&ready);
    let harness = &fixture.scope.harness;
    let owner = fixture.scope.coordinator.local(&ready.id).await.unwrap();
    harness.registry.detach_owner(&owner.token);
    assert!(!harness.registry.target_is_attached(&target));
    let snapshot = fixture.scope.row(&ready.id).await;
    assert_eq!(fixture.reconcile().await.unwrap(), 1);
    let received = receiver.attached_settings();
    assert_eq!(received.len(), 2);
    assert!(received[0].reopened_before_attach);
    assert!(!received[1].reopened_before_attach);
    assert_eq!(
        received[1].permission,
        layer3_adapter::PermissionLevel::Guarded
    );
    let current = fixture.scope.row(&ready.id).await;
    assert_eq!(
        current.get("retained_choice_warning_v1"),
        snapshot.get("retained_choice_warning_v1")
    );
    assert_eq!(fixture.scope.harness.stored(&ready.id).await, ready);
    fixture.scope.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn failed_choice_receipt_write_keeps_the_confirmed_writer_available() {
    let (fixture, receiver, ready) = retained_choice_reopen_fixture().await;
    receiver.track_retained_choices();
    // The collection accepts the existing Agent but rejects an advisory field.
    fixture
        .scope
        .database
        .run_command(doc! {
            "collMod": "agents",
            "validator": {"retained_choice_warning_v1": {"$exists": false}},
            "validationAction": "error",
        })
        .await
        .unwrap();
    assert_eq!(fixture.reconcile().await.unwrap(), 1);
    assert!(
        receiver
            .attached_settings()
            .last()
            .unwrap()
            .reopened_before_attach
    );
    assert!(fixture
        .scope
        .harness
        .registry
        .target_is_attached(&Harness::target(&ready)));
    assert!(!fixture
        .scope
        .row(&ready.id)
        .await
        .contains_key("retained_choice_warning_v1"));
    fixture.scope.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn waking_message_cannot_record_a_turn_before_choices_are_applied() {
    use cma_conversation_service::AgentMessageOutcome;
    use layer2_core::sandbox::{AgentOperationDelivery, AgentOperationError};

    let (fixture, receiver, ready) = retained_choice_reopen_fixture().await;
    receiver.track_retained_choices();
    let target = Harness::target(&ready);
    let h = &fixture.scope.harness;
    let owner = fixture.scope.coordinator.local(&ready.id).await.unwrap();
    h.backend.record_receiver_observations();
    let operations = AgentOperationService::new(h.store.clone(), h.registry.clone());
    let caller = retained_choice_owner(&ready);
    let claimed = owner
        .run(claim_waiting_message(h.store.as_ref(), &ready))
        .await
        .unwrap();
    let initial_log = h.store.agent_log(&ready.id, 0, 100).await.unwrap();
    let start = receiver.pause_attach_reply();
    let reconcile = fixture.reconcile();
    let check = async {
        start.0.notified().await;
        assert!(!h.registry.target_is_attached(&target));
        let waiting = owner
            .run(operations.execute_claimed_command(&caller, &claimed))
            .await
            .unwrap();
        assert_eq!(
            h.stored(&ready.id).await,
            ready,
            "no turn before the writer is published"
        );
        assert_eq!(
            h.store.agent_log(&ready.id, 0, 100).await.unwrap(),
            initial_log
        );
        assert!(matches!(
            waiting,
            Err(AgentOperationError::RuntimeAttachmentUnavailable(_))
        ));
        assert!(h.backend.prompt_acceptances().is_empty());
        start.1.notify_one();
    };
    let (published, ()) = tokio::time::timeout(Duration::from_secs(10), async {
        tokio::join!(reconcile, check)
    })
    .await
    .unwrap();
    assert_eq!(published.unwrap(), 1);
    assert!(
        receiver
            .attached_settings()
            .last()
            .unwrap()
            .reopened_before_attach
    );
    let AgentMessageOutcome::Dispatched(sent) = owner
        .run(operations.execute_claimed_command(&caller, &claimed))
        .await
        .unwrap()
        .unwrap()
    else {
        panic!("the same claimed command must dispatch after publication");
    };
    assert_eq!(sent.delivery, AgentOperationDelivery::WriteConfirmed);
    assert_eq!(h.backend.prompt_acceptances().len(), 1);
    fixture.scope.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn delayed_choice_notice_survives_a_claimed_turn_but_not_newer_confirmation() {
    use cma_conversation_service::AgentMessageOutcome;
    use layer2_core::sandbox::RetainedChoiceWarning;
    use layer3_adapter::RetainedChoiceRestore;

    for confirm_settings in [false, true] {
        let (fixture, _, ready) = retained_choice_reopen_fixture().await;
        let h = &fixture.scope.harness;
        let owner = fixture.scope.coordinator.local(&ready.id).await.unwrap();
        let before = h
            .store
            .read_runtime_attachment(&owner.token, None)
            .await
            .unwrap()
            .unwrap();
        // This fixture supplies the deferred restore result below, after another
        // caller uses the newly published writer.
        let claimed = if confirm_settings {
            None
        } else {
            Some(
                owner
                    .run(claim_waiting_message(h.store.as_ref(), &ready))
                    .await
                    .unwrap(),
            )
        };
        assert_eq!(fixture.reconcile().await.unwrap(), 1);
        let operations = AgentOperationService::new(h.store.clone(), h.registry.clone());
        let caller = retained_choice_owner(&ready);
        if let Some(claimed) = claimed {
            assert!(matches!(
                owner
                    .run(operations.execute_claimed_command(&caller, &claimed))
                    .await
                    .unwrap()
                    .unwrap(),
                AgentMessageOutcome::Dispatched(_)
            ));
            // The old selector sees zero rows on this same fixture. This
            // positive case would fail if the writer used that selector.
            let old_selector = doc! {
                "_id": ready.id.as_str(),
                "record.conversation.operation": mongodb::bson::serialize_to_bson(&before.agent.conversation.operation).unwrap(),
            };
            assert_eq!(
                fixture
                    .scope
                    .database
                    .collection::<Document>("agents")
                    .count_documents(old_selector)
                    .await
                    .unwrap(),
                0
            );
        } else {
            let mut changed = ready.settings();
            changed.model = "another-fixture-model".into();
            owner
                .run(operations.update_settings(&caller, &ready.id, changed))
                .await
                .unwrap()
                .unwrap();
            // Match the original settings byte for byte. The intervening
            // observed confirmation must still defeat the earlier receipt CAS.
            owner
                .run(operations.update_settings(&caller, &ready.id, ready.settings()))
                .await
                .unwrap()
                .unwrap();
            let row = fixture.scope.row(&ready.id).await;
            let applied = row.get_document("retained_choice_warning_v1").unwrap();
            assert_eq!(applied.get_str("warning").unwrap(), "applied");
        }
        owner
            .run(h.store.record_advisory_choice_restore(
                &before,
                &before,
                RetainedChoiceRestore::ModelAndEffortRefused,
                true,
            ))
            .await
            .unwrap();
        let current = h.stored(&ready.id).await;
        assert_eq!(current.conversation.settings, ready.conversation.settings);
        assert_eq!(
            h.store.retained_choice_warning(&current).await.unwrap(),
            if confirm_settings {
                None
            } else {
                Some(RetainedChoiceWarning::ModelAndEffort)
            },
            "a turn must preserve the notice, and a newer confirmed result must win"
        );
        fixture.scope.database.drop().await.unwrap();
    }
}

fn retained_choice_owner(agent: &Agent) -> Caller {
    Caller::new(
        agent.owner.clone(),
        Authorization::new([Capability::UseOwnSandboxes]),
    )
}

async fn claim_waiting_message(
    store: &crate::store::MongoSandboxStore,
    ready: &Agent,
) -> AdmittedAgentCommand {
    store.prepare_receiver_command_bindings().await;
    let parent = store.get_sandbox(&ready.sandbox_id).await.unwrap().unwrap();
    let waiting = store
        .receiver_fixture_message(ready, &parent, "wake-saved-choices")
        .await;
    let now = SystemTime::now();
    store
        .claim_observed_command(
            CommandClaimRequest {
                agent_id: ready.id.clone(),
                holder: "fixture-member".into(),
                now: rfc3339_at(now),
                expires_at: rfc3339_at(now + Duration::from_secs(30)),
            },
            &waiting.receipt.envelope.command_id,
            waiting.revision,
        )
        .await
        .unwrap()
        .unwrap()
}

async fn retained_choice_reopen_fixture() -> (
    RetainedConnectionFixture,
    Arc<super::ledger_hold_tests::ReceiverBackend>,
    Agent,
) {
    use layer2_core::sandbox::AgentSettings;

    let (scope, receiver) = scoped_receiver().await;
    let fixture = RetainedConnectionFixture::from_scope(scope);
    let ready = fixture
        .ready_without_local_route("native-revive-settings")
        .await;
    let ownership = retain_transition(
        &fixture,
        &ready,
        SandboxStatus::Reviving,
        MajorOpKind::ReviveSandbox,
        OpExecPhase::Executing,
    )
    .await;
    let store = &fixture.scope.harness.store;
    let settings = AgentSettings {
        model: "saved-fixture-model".into(),
        reasoning_effort: ThinkingEffort::XHigh,
        permission_mode: PermissionLevel::Guarded,
        system_prompt: None,
    };
    let rows = fixture.scope.database.collection::<Document>("agents");
    let filter = doc! {"_id": ready.id.as_str()};
    let operation = ownership
        .effect_keys(ready.sandbox_id.as_str())
        .supervisor_operation_key("revive.restore_reopen_batch");
    let parent = store.get_sandbox(&ready.sandbox_id).await.unwrap().unwrap();
    fixture
        .scope
        .harness
        .backend
        .record_fixture_reopen(
            &RuntimeHandle(parent.runtime.as_ref().unwrap().runtime_id.clone()),
            &AgentSlot::new(ready.id.as_str()),
            operation.as_str(),
            ownership.op_fence,
        )
        .await
        .unwrap();
    let attach = doc! {
        "record.conversation.settings": mongodb::bson::serialize_to_document(&settings).unwrap(),
        "runtime_attachment.rt_op_id": operation.as_str(),
        "runtime_attachment.authority_fence": i64::try_from(ownership.op_fence).unwrap(),
        "runtime_attachment.stream_id": mongodb::bson::Bson::Null,
    };
    assert_eq!(
        rows.update_one(filter, doc! {"$set":attach})
            .await
            .unwrap()
            .matched_count,
        1
    );
    publish_active(&fixture, &ready, &ownership).await;
    let current = store.get_agent(&ready.id).await.unwrap().unwrap();
    (fixture, receiver, current)
}

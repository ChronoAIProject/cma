use super::*;
use crate::store::agent_access_requests::grant::tests::{
    hot_notifying_fixture, hot_notifying_fixture_with_lease, pause_access_fixture,
    put_access_fixture_sandbox,
};
use crate::store::sandbox_mongo::record_bson;
use crate::store::sandboxes::sandbox_replacement_fields;
use cma_core_store::agent_command_store::AgentCommandStore;
use layer2_core::sandbox::agent_io::{
    AgentResponseStatus, CommandClaim, CommandDispatch, CommandFailure, CommandLedgerError,
    CommandReservation, CommandReservationResult,
};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::store::{SandboxMutationGuard, SandboxStore};

impl MongoSandboxStore {
    pub(in crate::store) async fn notification_reservation_for_test(
        &self,
        record: &AgentAccessRecord,
    ) -> CommandReservation {
        let (agent, sandbox) = self.verify_access_request_lineage(record).await.unwrap();
        let command = command(record);
        CommandReservation {
            binding: None,
            envelope: command.receipt.envelope,
            key_sha256: command.key_sha256,
            response_id: command.receipt.response_id,
            admitted_at: command.receipt.admitted_at,
            queue_deadline: command.queue_deadline,
            queue_capacity: 4,
            expected_agent_revision: agent.revision,
            parent: SandboxMutationGuard::capture(&sandbox),
            policy: layer2_core::resource_access::ResourcePolicyFence {
                sandbox_id: sandbox.id,
                sandbox_created_at: sandbox.created_at,
                policy_revision: 0,
            },
            authority_deadline: None,
            admission_audit: None,
        }
    }
}

async fn put_sandbox(store: &MongoSandboxStore, sandbox: &Sandbox) {
    sandbox.validate().unwrap();
    store
        .sandboxes
        .update_one(
            doc! {"_id":sandbox.id.as_str()},
            doc! {"$set":sandbox_replacement_fields(sandbox).unwrap()},
        )
        .await
        .unwrap();
}

async fn current_sandbox(store: &MongoSandboxStore, record: &AgentAccessRecord) -> Sandbox {
    store
        .get_sandbox(&record.requester.sandbox_id)
        .await
        .unwrap()
        .unwrap()
}

async fn insert_command(store: &MongoSandboxStore, command: &AdmittedAgentCommand) {
    command.validate().unwrap();
    store
        .agent_commands
        .insert_one(crate::store::agent_commands::command_document(command).unwrap())
        .await
        .unwrap();
}

async fn install_new_operation_fence(store: &MongoSandboxStore, record: &AgentAccessRecord) {
    let mut operation = ActiveOpLease::successor(
        None,
        "notification-new-operation".into(),
        MajorOpKind::ReviveSandbox,
        "notification-operation-holder".into(),
        now_millis(),
    )
    .unwrap();
    operation.op_fence = record.progress.sandbox_operation_fence.unwrap() + 1;
    let result = store
        .sandboxes
        .update_one(
            doc! {"_id": record.requester.sandbox_id.as_str()},
            doc! {"$set": {"op_lease": record_bson(&operation).unwrap()}},
        )
        .await
        .unwrap();
    assert_eq!(result.modified_count, 1);
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn mongo_notification_refuses_new_operation_fence_before_intent() {
    let (client, name, store, record) = hot_notifying_fixture().await;
    let sandbox = current_sandbox(&store, &record).await;
    install_new_operation_fence(&store, &record).await;
    let mut expected = sandbox;
    let observed = current_sandbox(&store, &record).await;
    let newer = observed.operation_lease().unwrap();
    assert_eq!(newer.op_id, "notification-new-operation");
    assert_eq!(
        newer.op_fence,
        record.progress.sandbox_operation_fence.unwrap() + 1
    );
    expected.hydrate_operation_lease(Some(newer.clone()));
    assert_eq!(observed, expected);

    let failed = store
        .prepare_access_notification(record.lease.as_ref().unwrap())
        .await
        .unwrap();
    assert_eq!(failed.phase, AgentAccessPhase::Failed);
    assert_eq!(failed.progress, record.progress);
    assert!(failed.lease.is_none());
    assert_eq!(
        store.agent_commands.count_documents(doc! {}).await.unwrap(),
        0
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn mongo_notification_reservation_rechecks_the_hot_grant_fence() {
    for (already_admitted, retained_lease, captured_fence) in [
        (false, None, 0),
        (true, Some(mongodb::bson::Bson::Null), 0),
        (true, Some(doc! {"op_fence": 7_i32}.into()), 7),
        (true, Some(doc! {"op_fence": 7_i64}.into()), 7),
    ] {
        let (client, name, store, record) =
            hot_notifying_fixture_with_lease(retained_lease, captured_fence).await;
        let lease = record.lease.as_ref().unwrap();
        let selected = store.prepare_access_notification(lease).await.unwrap();
        assert_eq!(selected.phase, AgentAccessPhase::Notifying);
        let sandbox_id = &selected.requester.sandbox_id;
        let request = store.notification_reservation_for_test(&selected).await;
        let fence = selected.progress.sandbox_operation_fence.unwrap();
        if !already_admitted {
            for (lease, error) in [
                (mongodb::bson::Bson::Null, CommandLedgerError::StaleClaim),
                (
                    doc! {"op_fence": 7_i32}.into(),
                    CommandLedgerError::StaleClaim,
                ),
                (
                    doc! {"op_fence": 7_i64}.into(),
                    CommandLedgerError::StaleClaim,
                ),
                (doc! {"op_fence": 0_i32}.into(), CommandLedgerError::Corrupt),
                (doc! {"op_fence": 0_i64}.into(), CommandLedgerError::Corrupt),
                (
                    doc! {"op_fence": [7_i64]}.into(),
                    CommandLedgerError::Corrupt,
                ),
            ] {
                store
                    .sandboxes
                    .update_one(
                        doc! {"_id": sandbox_id.as_str()},
                        doc! {"$set": {"op_lease": lease}},
                    )
                    .await
                    .unwrap();
                assert_eq!(
                    store
                        .reserve_command_at_sandbox_fence(request.clone(), 100)
                        .await,
                    Err(error),
                );
            }
            store
                .sandboxes
                .update_one(
                    doc! {"_id": sandbox_id.as_str()},
                    doc! {"$unset": {"op_lease": ""}},
                )
                .await
                .unwrap();
        }
        let original = if already_admitted {
            let CommandReservationResult::Created(command) = store
                .reserve_command_at_sandbox_fence(request.clone(), fence)
                .await
                .unwrap()
            else {
                panic!("first notification must be admitted once");
            };
            Some(command)
        } else {
            None
        };
        let original_id = original
            .as_ref()
            .map(|command| command.receipt.envelope.command_id.clone());
        install_new_operation_fence(&store, &selected).await;
        assert_eq!(
            store.reserve_command_at_sandbox_fence(request, fence).await,
            original.map_or(Err(CommandLedgerError::StaleClaim), |command| {
                Ok(CommandReservationResult::Existing(command))
            }),
        );
        assert_eq!(
            store.agent_commands.count_documents(doc! {}).await.unwrap(),
            u64::from(already_admitted),
        );
        // Simulate an older grant that persisted the same notification intent
        // before capture was introduced. It may recover only a durable command.
        let mut historical = selected;
        historical.progress.sandbox_operation_fence = None;
        store
            .agent_access_requests
            .replace_one(doc! {"_id": &historical.id}, document(&historical).unwrap())
            .await
            .unwrap();
        let recovered = store.prepare_access_notification(lease).await.unwrap();
        assert_eq!(recovered.notification_key(), historical.notification_key());
        assert_eq!(recovered.progress.notification_command_id, original_id);
        assert_eq!(
            recovered.phase,
            if already_admitted {
                AgentAccessPhase::Notifying
            } else {
                AgentAccessPhase::Failed
            }
        );
        client.database(&name).drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn mongo_notification_pause_before_intent_releases_scope_lock_for_later_revocation() {
    let (client, name, store, record) = hot_notifying_fixture().await;
    let lease = record.lease.as_ref().unwrap();
    let mut active = current_sandbox(&store, &record).await;
    let baseline = vec![
        ServiceId::new("chrono-llm-public"),
        ServiceId::new("ornn-api"),
    ];
    active.credential.reaches = baseline.clone();
    active.credential.reaches.push(ServiceId::new("api-github"));
    active.credential.reaches.sort();
    let mut paused = active.clone();
    pause_access_fixture(&mut paused);
    put_access_fixture_sandbox(&store, &paused).await;

    let failed = store.prepare_access_notification(lease).await.unwrap();
    assert_eq!(failed.phase, AgentAccessPhase::Failed);
    assert_eq!(
        failed.error.as_deref(),
        Some("agent_notification_runtime_changed")
    );
    assert!(failed.lease.is_none());
    assert_eq!(failed.progress, record.progress);
    assert_eq!(current_sandbox(&store, &record).await, paused);
    assert_eq!(
        store.agent_commands.count_documents(doc! {}).await.unwrap(),
        0
    );
    let reopened = MongoSandboxStore::open(&client, &name).await.unwrap();
    assert_eq!(
        reopened.read_access_request(&record.id).await.unwrap(),
        Some(failed)
    );
    assert_eq!(
        reopened.prepare_access_notification(lease).await,
        Err(AgentAccessError::Conflict)
    );

    // A later owner resume has advanced the lifecycle authority. The old
    // callback remains failed and cannot block a fresh optional-scope removal.
    let revive = ActiveOpLease::successor(
        paused.operation_lease(),
        "notification-owner-revive".into(),
        MajorOpKind::ReviveSandbox,
        "notification-operation-holder".into(),
        now_millis(),
    )
    .unwrap();
    active.hydrate_operation_lease(Some(revive));
    active.revision = paused.revision + 1;
    active.updated_at = layer2_core::now_rfc3339();
    put_access_fixture_sandbox(&reopened, &active).await;
    let Some(AgentAccessDecision::Approved { authorization, .. }) = &record.decision else {
        panic!()
    };
    let saved = reopened
        .replace_agent_service_access(
            &record.requester.owner,
            &record.requester.agent_id,
            baseline.clone(),
            active.credential.effective_reaches(),
            &baseline,
            authorization.clone(),
            "revoke-after-pause",
        )
        .await
        .unwrap();
    let claimed = reopened
        .claim_access_request("revocation-worker")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(claimed.id, saved.id);
    let updating = reopened
        .grant_live_access_request_services(claimed.lease.as_ref().unwrap())
        .await
        .unwrap();
    assert_eq!(updating.phase, AgentAccessPhase::Updating);
    assert_eq!(
        current_sandbox(&reopened, &record)
            .await
            .credential
            .effective_reaches(),
        baseline
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn mongo_notification_changed_runtime_after_intent_is_terminal_without_dispatch() {
    let (client, name, store, record) = hot_notifying_fixture().await;
    let lease = record.lease.as_ref().unwrap();
    let selected = store.prepare_access_notification(lease).await.unwrap();
    let mut sandbox = current_sandbox(&store, &record).await;
    sandbox.runtime.as_mut().unwrap().boot_id = Some("d".repeat(32));
    sandbox.revision += 1;
    put_sandbox(&store, &sandbox).await;
    let failed = store.prepare_access_notification(lease).await.unwrap();
    assert_eq!(failed.phase, AgentAccessPhase::Failed);
    assert_eq!(failed.progress, selected.progress);
    assert!(failed.lease.is_none());
    assert_eq!(
        store.agent_commands.count_documents(doc! {}).await.unwrap(),
        0
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn mongo_notification_prewrite_turn_retry_stops_after_lifecycle_changed() {
    let (client, name, store, record) = hot_notifying_fixture().await;
    let lease = record.lease.as_ref().unwrap();
    set_turn(&store, &record, Some(17)).await;
    let selected = store.prepare_access_notification(lease).await.unwrap();
    let mut command = command(&selected);
    command.status = AgentResponseStatus::Failed;
    command.work.failure = Some(CommandFailure {
        code: CommandFailureCode::TargetTurnChanged,
        at: fixtures::NOW.into(),
    });
    insert_command(&store, &command).await;
    set_turn(&store, &record, None).await;
    install_new_operation_fence(&store, &record).await;
    let failed = store.prepare_access_notification(lease).await.unwrap();
    assert_eq!(failed.phase, AgentAccessPhase::Failed);
    assert_eq!(
        failed.progress.notification_intent,
        selected.progress.notification_intent
    );
    assert_eq!(
        failed.progress.notification_command_id,
        Some(command.receipt.envelope.command_id)
    );
    assert_eq!(failed.notification_key(), selected.notification_key());
    assert_eq!(
        store.agent_commands.count_documents(doc! {}).await.unwrap(),
        1
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn mongo_notification_preserves_uncertain_and_confirmed_admission_after_lifecycle_changed() {
    for delivery in [
        AgentOperationDelivery::RecoveryRequired,
        AgentOperationDelivery::WriteConfirmed,
    ] {
        let (client, name, store, record) = hot_notifying_fixture().await;
        let lease = record.lease.as_ref().unwrap();
        set_turn(&store, &record, Some(19)).await;
        let selected = store.prepare_access_notification(lease).await.unwrap();
        let mut command = command(&selected);
        command.status = AgentResponseStatus::InProgress;
        command.work.dispatch = Some(CommandDispatch {
            claim: CommandClaim {
                agent_id: record.requester.agent_id.clone(),
                command_id: command.receipt.envelope.command_id.clone(),
                holder: "notification-runtime".into(),
                fence: 1,
            },
            operation_sequence: 1,
            turn_sequence: 19,
            runtime_generation: record.requester.runtime.provision_generation.unwrap(),
            fenced_at: fixtures::NOW.into(),
            delivery,
        });
        insert_command(&store, &command).await;
        set_turn(&store, &record, None).await;
        install_new_operation_fence(&store, &record).await;
        let recovered = store.prepare_access_notification(lease).await.unwrap();
        assert_eq!(recovered.phase, AgentAccessPhase::Notifying);
        assert_eq!(
            recovered.progress.notification_intent,
            selected.progress.notification_intent
        );
        assert_eq!(
            recovered.progress.notification_command_id,
            Some(command.receipt.envelope.command_id)
        );
        assert_eq!(recovered.notification_key(), selected.notification_key());
        assert_eq!(
            store.prepare_access_notification(lease).await.unwrap(),
            recovered
        );
        assert_eq!(
            store.agent_commands.count_documents(doc! {}).await.unwrap(),
            1
        );
        client.database(&name).drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn mongo_notification_ordinary_rotation_remains_retryable() {
    let (client, name, store, record) = hot_notifying_fixture().await;
    let lease = record.lease.as_ref().unwrap();
    let mut rotating = current_sandbox(&store, &record).await;
    let runtime = rotating.runtime.clone().unwrap();
    let at = layer2_core::now_rfc3339();
    rotating
        .revise_live_service_access(
            &record.requester.owner,
            record.approved_services().unwrap(),
            at.clone(),
        )
        .unwrap();
    assert!(rotating.needs_service_access_credential());
    assert!(rotating.credential.pending.is_none());
    put_sandbox(&store, &rotating).await;
    assert_eq!(
        store.prepare_access_notification(lease).await,
        Err(AgentAccessError::Conflict)
    );
    assert_eq!(
        store.read_access_request(&record.id).await.unwrap(),
        Some(record.clone())
    );
    let mut pending = rotating.credential.current.clone().unwrap();
    pending.generation = rotating.credential.next_generation().unwrap();
    pending.provider_key_id = "provider-rotation".into();
    pending.grant_fingerprint =
        layer2_core::profiles::content_digest(&rotating.credential.effective_reaches()).unwrap();
    rotating.credential.key_generation = pending.generation;
    rotating.credential.pending = Some(pending.clone());
    rotating.revision += 1;
    put_sandbox(&store, &rotating).await;
    assert_eq!(
        store.prepare_access_notification(lease).await,
        Err(AgentAccessError::Conflict)
    );
    assert_eq!(
        store.read_access_request(&record.id).await.unwrap(),
        Some(record.clone())
    );
    rotating
        .complete_live_credential_delivery(&runtime, &pending, at)
        .unwrap();
    assert!(!rotating.needs_service_access_credential());
    assert!(!rotating.credential.revoke_debt.is_empty());
    put_sandbox(&store, &rotating).await;
    assert_eq!(
        store.prepare_access_notification(lease).await,
        Err(AgentAccessError::Conflict)
    );
    assert_eq!(
        store.read_access_request(&record.id).await.unwrap(),
        Some(record.clone())
    );
    rotating.credential.revoke_debt.clear();
    rotating.revision += 1;
    put_sandbox(&store, &rotating).await;
    let selected = store.prepare_access_notification(lease).await.unwrap();
    assert_eq!(selected.phase, AgentAccessPhase::Notifying);
    assert!(selected.progress.notification_intent.is_some());
    client.database(&name).drop().await.unwrap();
}

struct AdvanceFenceOnLookup {
    store: std::sync::Arc<MongoSandboxStore>,
    record: AgentAccessRecord,
    drift: bool,
    calls: std::sync::atomic::AtomicUsize,
}

#[async_trait::async_trait]
impl layer2_core::sandbox::agent_io::AgentCommandAdmissionAuthority for AdvanceFenceOnLookup {
    async fn command_admission_authority(
        &self,
        _: &layer2_core::resource_access::CallerContext,
        _: &str,
        _: &layer2_core::resource_access::ResourceOwner,
    ) -> Result<AgentAuthorizationRevision, layer2_core::sandbox::agent_io::CommandAuthorizationError>
    {
        if self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 && self.drift {
            // Lookup runs after the worker's notification preparation. Fresh
            // command authorization now sees the newer Sandbox fence.
            install_new_operation_fence(&self.store, &self.record).await;
        }
        let AgentAccessDecision::Approved { authorization, .. } =
            self.record.decision.as_ref().unwrap()
        else {
            panic!("fixture grant is approved");
        };
        Ok(authorization.clone())
    }
}

impl MongoSandboxStore {
    pub(in crate::store) async fn run_access_notification_for_test(
        self: &std::sync::Arc<Self>,
        prepared: &AgentAccessRecord,
        drift: bool,
    ) {
        use crate::agent_access_worker::AgentAccessWorker;
        use crate::auth::{AuthMode, AuthState};
        use crate::trigger::CmaServiceConnectionBroker;
        use cma_conversation_service::agent_command_service::AgentCommandService;
        use layer2_core::resource_access::{
            CallerContext, CredentialContext, CredentialSource, ResourceAccessService,
            ResourceActor,
        };
        use layer2_core::{Authorization, Caller, Capability};
        use std::sync::{
            atomic::{AtomicUsize, Ordering},
            Arc,
        };

        let (agent, sandbox) = self.verify_access_request_lineage(prepared).await.unwrap();

        let lease = prepared.lease.as_ref().unwrap();
        let subject = prepared.requester.owner.clone();
        let mode = AuthMode::Trusted {
            subject: subject.to_string(),
        };
        let auth =
            AuthState::in_memory(crate::auth::http_projection::PROJECTION, mode.clone(), None);
        let broker = Arc::new(
            CmaServiceConnectionBroker::from_auth_config(&mode, None, auth.clone()).unwrap(),
        );
        let access = Arc::new(ResourceAccessService::new(self.clone(), auth.clone()));
        let authority = Arc::new(AdvanceFenceOnLookup {
            store: self.clone(),
            record: prepared.clone(),
            drift,
            calls: AtomicUsize::new(0),
        });
        let commands = AgentCommandService::new(self.clone(), access, authority.clone());
        let worker =
            AgentAccessWorker::new(self.clone(), auth, broker, commands, lease.holder.clone());
        let context = CallerContext {
            caller: Caller::new(
                subject.clone(),
                Authorization::new([Capability::UseOwnSandboxes]),
            ),
            actor: ResourceActor::Human {
                subject: subject.clone(),
            },
            credential_source: CredentialSource::Retained,
            credential: CredentialContext {
                issuer: "synthetic".into(),
                subject,
                credential_id: "notification-worker-fixture".into(),
            },
            memberships: Vec::new(),
        };

        worker
            .notify(prepared, &context, "fixture-caller", &agent, &sandbox)
            .await
            .unwrap();
        assert_eq!(authority.calls.load(Ordering::SeqCst), 2);
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn mongo_notification_worker_uses_prepared_fence_at_command_reservation() {
    for drift in [false, true] {
        let (client, name, store, record) = hot_notifying_fixture().await;
        let lease = record.lease.as_ref().unwrap();
        let prepared = store.prepare_access_notification(lease).await.unwrap();
        assert!(prepared.progress.notification_intent.is_some());
        assert_eq!(prepared.progress.sandbox_operation_fence, Some(0));
        store
            .run_access_notification_for_test(&prepared, drift)
            .await;
        let result = store
            .agent_access_request(&record.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(result.notification_key(), prepared.notification_key());
        assert_eq!(
            store.agent_commands.count_documents(doc! {}).await.unwrap(),
            u64::from(!drift)
        );
        if drift {
            assert_eq!(result.phase, AgentAccessPhase::Failed);
            assert_eq!(
                result.error.as_deref(),
                Some("agent_notification_runtime_changed")
            );
            assert!(result.lease.is_none());
            assert!(result.progress.notification_command_id.is_none());
        } else {
            assert_eq!(result.phase, AgentAccessPhase::Notifying);
            let id = result.progress.notification_command_id.as_ref().unwrap();
            let command = store.get_command(id).await.unwrap().unwrap();
            assert_eq!(
                command.receipt.envelope.command,
                prepared.notification_command().unwrap()
            );
        }
        client.database(&name).drop().await.unwrap();
    }
}

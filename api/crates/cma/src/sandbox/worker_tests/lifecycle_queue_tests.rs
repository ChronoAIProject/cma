use super::*;

use layer2_core::profiles::{
    AgentProfileContent, AgentProfileSnapshot, PermissionLevel, ThinkingEffort,
};
use layer2_core::sandbox::lifecycle::OpExecPhase;
use layer2_core::sandbox::store::{AgentStore, SandboxWorkerStore};
use layer2_core::sandbox::{
    Agent, AgentMessageAssembly, AgentMessageOutcome, AgentOperationDelivery, AgentOrigin,
    AgentStatus, AgentUpdateRecorder, AgentWorkState, ConversationState, QueuedMessageState,
    SandboxHome, QUEUED_MESSAGE_DISPATCH_GRACE_SECONDS,
};
use layer2_core::{AgentId, AgentProfileId, RuntimeCapability};
use layer3_adapter::{
    ConversationInput, ConversationInputSender, ConversationUpdate, HomeVolumePolicy,
    HomeVolumeReceipt, PromptResponse, TurnStopReason,
};

pub(super) mod b3_mongo_contracts {
    use super::*;
    use crate::sandbox::scoped_sandbox_effects::RetainedSandboxEffects;
    use crate::store::{MongoSandboxCredentialStore, MongoSandboxStore};

    pub(in crate::sandbox::worker_tests) async fn retained_worker(
        store: Arc<MongoSandboxStore>,
        adapter: Arc<dyn SandboxAdapter>,
    ) -> Arc<SandboxWorker> {
        retained_worker_for(store, adapter, "fixture-member").await
    }

    async fn retained_worker_for(
        store: Arc<MongoSandboxStore>,
        adapter: Arc<dyn SandboxAdapter>,
        holder: &str,
    ) -> Arc<SandboxWorker> {
        let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
        let registry = Arc::new(LiveAgentRegistry::default());
        SandboxWorker::new(
            SandboxWorkerDependencies {
                store: store.clone(),
                adapter,
                credentials: harness.credentials,
                workspaces: Arc::new(WorkspaceRecorder {
                    actions: harness.actions.clone(),
                }),
                registry: registry.clone(),
                updates: DurableAgentUpdateRecorder::new(store.clone()),
                operations: AgentOperationService::new(store, registry),
            },
            SandboxWorkerConfig::new(holder, "test", runtime_image(), harness.policy),
        )
    }

    async fn retained_effects(
        worker: &Arc<SandboxWorker>,
        store: Arc<MongoSandboxStore>,
        adapter: Arc<dyn SandboxAdapter>,
        custody: Arc<MongoSandboxCredentialStore>,
    ) -> RetainedSandboxEffects {
        let credentials = Harness::new(Vec::new(), 0, Duration::from_secs(60))
            .await
            .credentials;
        RetainedSandboxEffects {
            worker: Arc::downgrade(worker),
            store: store.clone(),
            managed_credentials: None,
            credential_store: custody.clone(),
            image_update: crate::sandbox::native_image_update::NativeImageUpdate::new(
                store,
                adapter,
                Arc::new(crate::sandbox::funding::NoopFundingAdapter),
                credentials,
                custody,
                "test".into(),
            ),
        }
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn all_revive_causes_pin_original_image_after_release_change() {
        crate::store::MongoSandboxStore::verify_all_revive_causes_use_the_retained_image().await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn op7_admission_pins_retained_image_and_followup_in_one_write() {
        crate::store::MongoSandboxStore::verify_op7_admission_pins_retained_image_and_followup()
            .await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn c1b_paused_update_replays_pinned_two_stage_intent() {
        super::super::lifecycle_queue_conflict_tests::verify_c1b_paused_update_replay().await;
    }

    pub(in crate::sandbox::worker_tests) async fn complete_c1b_retained_revive(
        store: Arc<MongoSandboxStore>,
        ctx: &crate::sandbox::worker::fenced_timeout::OperationContext,
        reviving: &Sandbox,
    ) -> Sandbox {
        use crate::sandbox::worker::fenced_timeout::Confirmed;
        use crate::sandbox::worker::lifecycle::reopen_owned::{
            ReopenAttempt, ReopenAuthority, RetainedReopenBatch,
        };
        use layer3_adapter::wire::v4::{CredentialPlan, RuntimeIdentity};
        use layer3_adapter::{RuntimeCredential, RuntimeStatus};

        let source = reviving.retained_runtime_binding().unwrap();
        let home = &reviving.retained_home_recovery().unwrap().home_identity;
        let boot = "b".repeat(32);
        let status: RuntimeStatus = serde_json::from_value(serde_json::json!({
            "sandbox_id": reviving.id.as_str(),
            "generation": ctx.runtime_generation,
            "home_identity": home,
            "boot_id": &boot,
            "installation_ready": true,
            "credential_ready": true,
            "restore_pending": false,
            "agent_processes": 0,
        }))
        .unwrap();
        let adapter = Arc::new(RetainedRuntimeObservation {
            reopen_runtime: Some(status),
            expected_resume_image: Some(source.runtime_version.clone()),
            ..Default::default()
        });
        let worker = retained_worker(store.clone(), adapter).await;
        let (handle, observed) = worker
            .resume_retained_sandbox(
                &store,
                ctx,
                reviving,
                &source.runtime_version,
                ctx.runtime_generation,
                None,
            )
            .await
            .unwrap();
        let now = store
            .sandbox_phases("reviving")
            .server_time_ms()
            .await
            .unwrap();
        let batch = RetainedReopenBatch::new(
            ReopenAuthority {
                lease: &ctx.lease,
                originating_fence: ctx.lease.originating_fence(),
                owner_epoch: ctx.owner_epoch,
                runtime: RuntimeIdentity {
                    sandbox_id: reviving.id.to_string(),
                    generation: ctx.runtime_generation,
                    home_identity: home.clone(),
                    boot_id: boot,
                },
                attempt: ReopenAttempt::Revive,
                now_ms: now,
            },
            CredentialPlan {
                value: RuntimeCredential::new(""),
                custody_generation: None,
                github_route: None,
            },
            Vec::new(),
            Vec::new(),
        )
        .unwrap();
        let receipt = worker
            .dispatch_retained_reopen(&store, ctx, reviving, &handle, &observed, batch)
            .await
            .unwrap();
        assert_eq!(
            receipt
                .publish(&store, ctx, now, &layer2_core::now_rfc3339())
                .await
                .unwrap(),
            Confirmed::Applied(())
        );
        store.get_sandbox(&reviving.id).await.unwrap().unwrap()
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn op6_admission_keeps_the_running_generation_and_home() {
        crate::store::MongoSandboxStore::verify_op6_admission_keeps_the_running_generation_and_home()
            .await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn queue_completion_conflict_preserves_concurrently_admitted_message() {
        super::super::lifecycle_queue_conflict_tests::verify_revive_preserves_concurrently_admitted_command()
            .await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn native_lifecycle_sweep_respects_active_lease_and_rejects_stale_completion() {
        use crate::sandbox::scoped_sandbox_effects::SandboxReceiver;
        use crate::sandbox::worker::fenced_timeout::Outcome;
        use crate::sandbox::worker::SandboxReceiverCustody;
        use mongodb::bson::{doc, Document};

        let uri =
            std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable Mongo URI is required");
        let client = mongodb::Client::with_uri_str(&uri).await.unwrap();
        let database = format!("b3_pause_sweep_{}", uuid::Uuid::new_v4().simple());
        let store = Arc::new(MongoSandboxStore::open(&client, &database).await.unwrap());
        let (active, original, _, _) = store.admit_retained_pause_fixture().await;
        let rows = client
            .database(&database)
            .collection::<Document>("sandboxes");
        let filter = doc! {"_id": active.id.as_str(), "op_lease.op_id": &original.lease.op_id};
        let other = "fixture-previous-member";
        assert_eq!(
            rows.update_one(
                filter.clone(),
                doc! {"$set": {"op_lease.owner_member": other}}
            )
            .await
            .unwrap()
            .modified_count,
            1
        );
        let stale = store
            .read_admitted_sandbox_operation(
                &active.id,
                layer2_core::sandbox_shard_id(active.id.as_str()),
            )
            .await
            .unwrap()
            .unwrap();
        assert_eq!(stale.lease.owner_member, other);

        let adapter = Arc::new(RetainedRuntimeObservation::default());
        let worker = retained_worker(store.clone(), adapter.clone()).await;
        let previous_worker = retained_worker_for(store.clone(), adapter.clone(), other).await;
        let custody =
            Arc::new(MongoSandboxStore::retained_revive_fixture_custody(&client, &database).await);
        let receiver: Arc<dyn SandboxReceiverCustody> = Arc::new(PauseSuccessorReceiver {
            store: store.clone(),
            previous: stale.clone(),
        });
        let effects =
            retained_effects(&worker, store.clone(), adapter.clone(), custody.clone()).await;
        let previous_effects =
            retained_effects(&previous_worker, store.clone(), adapter.clone(), custody).await;
        worker
            .install_scoped_operations(store.clone(), SandboxReceiver(receiver), effects)
            .unwrap();
        assert_eq!(worker.run_due(SystemTime::now()).await.unwrap(), 0);
        assert_eq!(adapter.suspend_calls(), 0);

        let now_ms = store
            .sandbox_phases("pausing")
            .server_time_ms()
            .await
            .unwrap();
        assert_eq!(
            rows.update_one(
                filter,
                doc! {"$set": {"op_lease.lease_until_ms": now_ms - 1}}
            )
            .await
            .unwrap()
            .modified_count,
            1
        );
        adapter.confirm_compute_absence();
        assert_eq!(worker.run_due(SystemTime::now()).await.unwrap(), 1);
        let paused = store.get_sandbox(&active.id).await.unwrap().unwrap();
        assert_eq!(paused.status, SandboxStatus::Paused);
        assert_eq!(paused.lifecycle.home, active.lifecycle.home);
        assert_eq!(adapter.suspend_calls(), 1);

        let outcome = previous_worker
            .execute_admitted(&store, &stale, &previous_effects)
            .await
            .unwrap();
        assert_eq!(outcome, Outcome::StaleFence);
        assert_eq!(store.get_sandbox(&active.id).await.unwrap(), Some(paused));
        assert_eq!(adapter.suspend_calls(), 1);
        client.database(&database).drop().await.unwrap();
    }

    struct PauseSuccessorReceiver {
        store: Arc<MongoSandboxStore>,
        previous: crate::sandbox::worker::fenced_timeout::OperationContext,
    }

    #[async_trait::async_trait]
    impl crate::sandbox::worker::SandboxReceiverCustody for PauseSuccessorReceiver {
        async fn confirm_operation(
            &self,
            scope: &layer2_core::agent_ownership::WorkScope<'_>,
            claim: &crate::sandbox::worker::fenced_timeout::OperationContext,
        ) -> Result<
            Option<crate::agent_manager::takeover::SandboxOperationAuthority>,
            layer2_core::sandbox::SandboxStoreError,
        > {
            use crate::agent_manager::takeover::{
                ConfirmedSandboxReceiver, SandboxOperationAuthority,
            };
            use crate::sandbox::worker::fenced_timeout::QuiescenceTarget;
            use layer3_adapter::owner_protocol::{
                SandboxOwnerAcknowledgement, SandboxTransportOwner, OWNER_PROTOCOL_VERSION,
            };
            use layer3_adapter::wire::v4::RuntimeIdentity;

            assert_eq!(scope.member_instance_id, "fixture-member");
            assert_eq!(self.previous.lease.owner_member, "fixture-previous-member");
            assert_eq!(claim.lease.owner_member, scope.member_instance_id);
            assert_eq!(claim.owner_epoch, self.previous.owner_epoch + 1);
            assert_eq!(claim.lease.op_id, self.previous.lease.op_id);
            assert_eq!(
                claim.lease.originating_fence(),
                self.previous.lease.originating_fence()
            );
            assert!(claim.lease.op_fence > self.previous.lease.op_fence);
            assert_eq!(
                claim.lease.deadline_at_ms,
                self.previous.lease.deadline_at_ms
            );
            assert_eq!(claim.quiescence_target, self.previous.quiescence_target);
            assert_eq!(
                self.store
                    .read_admitted_sandbox_operation(
                        &claim.sandbox_id,
                        layer2_core::sandbox_shard_id(claim.sandbox_id.as_str()),
                    )
                    .await?
                    .as_ref(),
                Some(claim)
            );
            let QuiescenceTarget::RetainedRuntime {
                runtime_id,
                boot_id,
                home_identity,
            } = &claim.quiescence_target
            else {
                panic!("Pause must retain its exact runtime, boot and Home");
            };
            let observed_at = tokio::time::Instant::now();
            let now_ms = self
                .store
                .sandbox_phases("pausing")
                .server_time_ms()
                .await?;
            let Some(remaining) = claim
                .lease
                .lease_until_ms
                .min(claim.lease.deadline_at_ms)
                .checked_sub(now_ms)
                .filter(|remaining| *remaining > 0)
                .and_then(|remaining| u64::try_from(remaining).ok())
            else {
                return Ok(None);
            };
            Ok(Some(SandboxOperationAuthority::Receiver(
                ConfirmedSandboxReceiver {
                    handle: RuntimeHandle::new(runtime_id),
                    acknowledgement: SandboxOwnerAcknowledgement {
                        owner: SandboxTransportOwner {
                            protocol: OWNER_PROTOCOL_VERSION,
                            runtime: RuntimeIdentity {
                                sandbox_id: claim.sandbox_id.to_string(),
                                generation: claim.runtime_generation,
                                home_identity: home_identity.clone(),
                                boot_id: boot_id.clone(),
                            },
                            instance_id: claim.lease.owner_member.clone(),
                            epoch: claim.owner_epoch,
                        },
                    },
                    valid_until: observed_at + Duration::from_millis(remaining),
                },
            )))
        }
    }

    #[derive(Default)]
    struct RetainedRuntimeObservation {
        checking_absence: tokio::sync::Notify,
        compute_absent: tokio::sync::Notify,
        suspend_calls: std::sync::atomic::AtomicUsize,
        cancellation_boot: std::sync::Mutex<Option<String>>,
        fenced_permit: std::sync::Mutex<Option<layer3_adapter::RuntimeTransitionPermit>>,
        absence_request: std::sync::Mutex<Option<layer3_adapter::RuntimeAdoptionRequest>>,
        active_successor: Option<u64>,
        suspended_generation: std::sync::Mutex<Option<u64>>,
        failed_reopen_slot: Option<AgentId>,
        reopen_runtime: Option<layer3_adapter::RuntimeStatus>,
        expected_resume_image: Option<String>,
        received_credential_generation: std::sync::Mutex<Option<u64>>,
        received_credentials: std::sync::Mutex<Vec<layer3_adapter::RuntimeCredential>>,
    }

    impl RetainedRuntimeObservation {
        fn confirm_compute_absence(&self) {
            self.compute_absent.notify_one();
        }

        fn suspend_calls(&self) -> usize {
            self.suspend_calls
                .load(std::sync::atomic::Ordering::Relaxed)
        }
    }

    #[async_trait::async_trait]
    impl SandboxAdapter for RetainedRuntimeObservation {
        fn capabilities(&self) -> layer3_adapter::AdapterCapabilities {
            Default::default()
        }

        async fn reconnect_agent(
            &self,
            _: &RuntimeHandle,
            _: u64,
            _: &layer3_adapter::AgentOpenRequest,
            _: &str,
            _: tokio::sync::mpsc::Sender<ConversationUpdate>,
        ) -> layer3_adapter::Result<layer3_adapter::ConversationChannel> {
            panic!("retained lifecycle must reopen conversations through the batch adapter")
        }

        async fn provision(
            &self,
            _: &layer3_adapter::SandboxSpec,
        ) -> layer3_adapter::Result<RuntimeHandle> {
            panic!("Pause must keep its runtime")
        }

        async fn resources(
            &self,
            _: &RuntimeHandle,
        ) -> layer3_adapter::Result<layer3_adapter::ResourceReading> {
            panic!("Pause must rely on exact compute observation")
        }

        async fn teardown(&self, _: &RuntimeHandle) -> layer3_adapter::Result<()> {
            panic!("Pause must keep its provider object and home")
        }

        async fn restore_and_reopen_batch(
            &self,
            _: &RuntimeHandle,
            request: &layer3_adapter::wire::v4::RestoreAndReopenBatchRequest,
        ) -> layer3_adapter::Result<layer3_adapter::wire::v4::RestoreAndReopenBatchResponse>
        {
            use layer3_adapter::wire::v4::{
                AgentFault, AgentReopenOutcome, Reopened, RestoreAndReopenBatchReceipt,
                RestoreAndReopenBatchResponse,
            };

            *self.received_credential_generation.lock().unwrap() =
                request.request.credential.custody_generation;
            self.received_credentials
                .lock()
                .unwrap()
                .push(request.request.credential.value.clone());
            let outcomes = request
                .request
                .agents
                .iter()
                .map(|slot| {
                    if self
                        .failed_reopen_slot
                        .as_ref()
                        .is_some_and(|failed| slot.agent_id.as_str() == failed.as_str())
                    {
                        AgentReopenOutcome::AgentFault(AgentFault {
                            agent_id: slot.agent_id.clone(),
                            code: "conversation_unavailable".into(),
                            detail: "recorded fixture conversation cannot be opened".into(),
                        })
                    } else {
                        AgentReopenOutcome::Reopened(Reopened {
                            agent_id: slot.agent_id.clone(),
                            conversation_id: slot.conversation_id.clone(),
                        })
                    }
                })
                .collect();
            Ok(RestoreAndReopenBatchResponse::new(
                request.authority_fence,
                RestoreAndReopenBatchReceipt {
                    rt_op_id: request.request.rt_op_id.clone(),
                    agents: outcomes,
                },
            ))
        }

        async fn runtime_status(
            &self,
            _: &RuntimeHandle,
        ) -> layer3_adapter::Result<layer3_adapter::RuntimeStatus> {
            Ok(self
                .reopen_runtime
                .clone()
                .expect("fixture receiver status"))
        }

        async fn prepare_runtime_transition(
            &self,
            request: &layer3_adapter::RuntimeAdoptionRequest,
            operation_id: &str,
            action: layer3_adapter::RuntimeTransitionAction,
        ) -> layer3_adapter::Result<layer3_adapter::RuntimeTransitionPermit> {
            let authority = request
                .spec
                .home_volume
                .as_ref()
                .unwrap()
                .receipt
                .native_authority
                .as_ref()
                .unwrap();
            Ok(layer3_adapter::RuntimeTransitionPermit {
                runtime: request.handle.clone(),
                generation: request.generation,
                controller_uid: authority.sandbox_uid.clone(),
                resource_version: "fixture-version".into(),
                operation_id: operation_id.into(),
                action,
            })
        }

        async fn suspend_runtime_with_permit(
            &self,
            request: &layer3_adapter::RuntimeAdoptionRequest,
            permit: &layer3_adapter::RuntimeTransitionPermit,
        ) -> layer3_adapter::Result<()> {
            self.suspend_calls
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            assert_eq!(permit.runtime, request.handle);
            assert_eq!(permit.generation, request.generation);
            assert_eq!(
                permit.action,
                layer3_adapter::RuntimeTransitionAction::Suspend
            );
            if let Some(successor) = self.active_successor {
                assert!(self.fenced_permit.lock().unwrap().is_some());
                assert_eq!(request.generation, successor);
            }
            *self.suspended_generation.lock().unwrap() = Some(request.generation);
            Ok(())
        }

        async fn resume_runtime_with_permit(
            &self,
            previous: &layer3_adapter::RuntimeAdoptionRequest,
            successor: &layer3_adapter::RuntimeProvisionRequest,
            permit: &layer3_adapter::RuntimeTransitionPermit,
        ) -> layer3_adapter::Result<RuntimeHandle> {
            let expected = self
                .expected_resume_image
                .as_deref()
                .expect("fixture resumes");
            assert_eq!(previous.spec.runtime_image.as_deref(), Some(expected));
            assert_eq!(successor.spec.runtime_image.as_deref(), Some(expected));
            assert_eq!(successor.spec.home_volume, previous.spec.home_volume);
            assert!(successor.generation > previous.generation);
            assert_eq!(
                permit.action,
                layer3_adapter::RuntimeTransitionAction::Resume
            );
            assert_eq!(permit.generation, previous.generation);
            assert_eq!(permit.runtime, previous.handle);
            Ok(previous.handle.clone())
        }

        async fn verify_suspended_runtime(
            &self,
            request: &layer3_adapter::RuntimeAdoptionRequest,
        ) -> layer3_adapter::Result<()> {
            if let Some(successor) = self.active_successor {
                if request.generation != successor
                    || *self.suspended_generation.lock().unwrap() != Some(successor)
                {
                    return Err(layer3_adapter::AdapterError::Unavailable(
                        "the revived generation still has compute".into(),
                    ));
                }
            }
            *self.absence_request.lock().unwrap() = Some(request.clone());
            self.checking_absence.notify_one();
            self.compute_absent.notified().await;
            Ok(())
        }

        async fn fence_runtime_transition(
            &self,
            request: &layer3_adapter::RuntimeAdoptionRequest,
            permit: &layer3_adapter::RuntimeTransitionPermit,
        ) -> layer3_adapter::Result<()> {
            assert_eq!(request.handle, permit.runtime);
            assert_eq!(request.generation, permit.generation);
            *self.fenced_permit.lock().unwrap() = Some(permit.clone());
            Ok(())
        }

        async fn inspect_runtime(
            &self,
            request: &layer3_adapter::RuntimeAdoptionRequest,
        ) -> layer3_adapter::Result<Option<layer3_adapter::RuntimeInspection>> {
            assert!(self.fenced_permit.lock().unwrap().is_some());
            let boot_id = self.cancellation_boot.lock().unwrap().clone().unwrap();
            let status = serde_json::from_value(serde_json::json!({
                "sandbox_id": request.spec.sandbox_id,
                "generation": request.generation,
                "home_identity": request.spec.home_volume.as_ref().unwrap().identity().unwrap(),
                "boot_id": boot_id,
                "installation_ready": true,
                "credential_ready": true,
                "restore_pending": false,
                "agent_processes": 0,
            }))
            .unwrap();
            Ok(Some(layer3_adapter::RuntimeInspection {
                observation: layer3_adapter::RuntimeObservation {
                    sandbox_id: request.spec.sandbox_id.clone(),
                    generation: request.generation,
                    handle: request.handle.clone(),
                    image_sha256: "fixture-image".into(),
                    spec_fingerprint: "fixture-spec".into(),
                    runtime_contract: layer3_adapter::RUNTIME_CONTRACT_VERSION.to_string(),
                    lifecycle: layer3_adapter::RuntimeLifecycle {
                        state: "Running".into(),
                        reason: None,
                    },
                },
                status: Some(status),
            }))
        }
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn supplied_credential_survives_pause_and_revive_without_a_managed_issuer() {
        use crate::sandbox::worker::fenced_timeout::Outcome;
        use crate::sandbox::SandboxCredentialCustody;
        use cma_service_migrations::atomic_lifecycle::OUTBOX_DEBTS;
        use layer3_adapter::{RuntimeCredential, RuntimeStatus};
        use mongodb::bson::{doc, Document};

        let uri =
            std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable Mongo URI is required");
        let client = mongodb::Client::with_uri_str(&uri).await.unwrap();
        let database = format!("b3_provided_credential_{}", uuid::Uuid::new_v4().simple());
        let store = Arc::new(MongoSandboxStore::open(&client, &database).await.unwrap());
        let custody =
            Arc::new(MongoSandboxStore::retained_revive_fixture_custody(&client, &database).await);
        let at = layer2_core::now_rfc3339();
        let (original, material) = store
            .admit_provided_credential_pause_fixture(&custody, &at)
            .await;
        let shard = layer2_core::sandbox_shard_id(original.id.as_str());
        let pause_context = store
            .read_admitted_sandbox_operation(&original.id, shard)
            .await
            .unwrap()
            .unwrap();
        let pause_adapter = Arc::new(RetainedRuntimeObservation::default());
        pause_adapter.compute_absent.notify_one();
        let pause_worker = retained_worker(store.clone(), pause_adapter.clone()).await;
        let pause_effects = retained_effects(
            &pause_worker,
            store.clone(),
            pause_adapter.clone(),
            custody.clone(),
        )
        .await;
        assert!(matches!(
            pause_worker
                .execute_admitted(&store, &pause_context, &pause_effects)
                .await
                .unwrap(),
            Outcome::Published
        ));
        let paused = store.get_sandbox(&original.id).await.unwrap().unwrap();
        assert_eq!(paused.status, SandboxStatus::Paused);
        assert_eq!(paused.credential, original.credential);
        assert_eq!(paused.lifecycle.home, original.lifecycle.home);
        assert!(pause_adapter
            .received_credentials
            .lock()
            .unwrap()
            .is_empty());
        let expected = RuntimeCredential::new(material.value.expose());
        let paused_custody = custody.list(&original.id).await.unwrap();
        let [retained] = paused_custody.as_slice() else {
            panic!("expected exactly one provided key after Pause");
        };
        assert_eq!(retained.authority, material.authority);
        assert_eq!(RuntimeCredential::new(retained.value.expose()), expected);

        let reviving = store
            .admit_provided_credential_revive_fixture(&paused, &layer2_core::now_rfc3339())
            .await;
        let context = store
            .read_admitted_sandbox_operation(&reviving.id, shard)
            .await
            .unwrap()
            .unwrap();
        let recorded = reviving.retained_runtime_binding().unwrap();
        let boot_id = "b".repeat(32);
        let runtime: RuntimeStatus = serde_json::from_value(serde_json::json!({
            "sandbox_id": reviving.id.as_str(),
            "generation": context.runtime_generation,
            "home_identity": &reviving.retained_home_recovery().unwrap().home_identity,
            "boot_id": &boot_id,
            "installation_ready": true,
            "credential_ready": true,
            "restore_pending": false,
            "agent_processes": 0,
        }))
        .unwrap();
        let adapter = Arc::new(RetainedRuntimeObservation {
            reopen_runtime: Some(runtime),
            expected_resume_image: Some(recorded.runtime_version.clone()),
            ..Default::default()
        });
        let worker = retained_worker(store.clone(), adapter.clone()).await;
        let effects =
            retained_effects(&worker, store.clone(), adapter.clone(), custody.clone()).await;
        assert!(matches!(
            worker
                .execute_admitted(&store, &context, &effects)
                .await
                .unwrap(),
            Outcome::Published
        ));
        let active = store.get_sandbox(&reviving.id).await.unwrap().unwrap();
        assert_eq!(active.status, SandboxStatus::Active);
        assert_eq!(active.credential, original.credential);
        assert_eq!(active.lifecycle.home, reviving.lifecycle.home);
        let binding = active.runtime.as_ref().unwrap();
        assert_eq!(binding.runtime_version, recorded.runtime_version);
        assert_eq!(binding.boot_id.as_ref(), Some(&boot_id));
        assert_eq!(
            *adapter.received_credential_generation.lock().unwrap(),
            active
                .credential
                .current
                .as_ref()
                .map(|authority| authority.generation)
        );
        assert_eq!(
            adapter.received_credentials.lock().unwrap().as_slice(),
            std::slice::from_ref(&expected)
        );
        let revived_custody = custody.list(&original.id).await.unwrap();
        let [retained] = revived_custody.as_slice() else {
            panic!("expected exactly one provided key after Revive");
        };
        assert_eq!(retained.authority, material.authority);
        assert_eq!(RuntimeCredential::new(retained.value.expose()), expected);
        assert!(custody.revocations(&original.id).await.unwrap().is_empty());
        assert_eq!(
            client
                .database(&database)
                .collection::<Document>("sandbox_credential_issuance")
                .count_documents(doc! {"_id": original.id.as_str()})
                .await
                .unwrap(),
            0
        );
        assert_eq!(
            client
                .database(&database)
                .collection::<Document>(OUTBOX_DEBTS)
                .count_documents(
                    doc! {"sandbox_id": original.id.as_str(), "kind": "credential_revoke"}
                )
                .await
                .unwrap(),
            0
        );
        client.database(&database).drop().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn pause_waits_for_pod_absence_and_keeps_bound_home() {
        use crate::sandbox::worker::fenced_timeout::{Outcome, PhaseBError};

        let uri =
            std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable Mongo URI is required");
        let client = mongodb::Client::with_uri_str(uri).await.unwrap();
        let database = format!("b3_pause_absence_{}", uuid::Uuid::new_v4().simple());
        let store = Arc::new(MongoSandboxStore::open(&client, &database).await.unwrap());
        let (active, operation, live, terminal_agents) = store.admit_retained_pause_fixture().await;
        let adapter = Arc::new(RetainedRuntimeObservation::default());
        let worker = retained_worker(store.clone(), adapter.clone()).await;
        let effects = retained_effects(
            &worker,
            store.clone(),
            adapter.clone(),
            Arc::new(MongoSandboxStore::retained_revive_fixture_custody(&client, &database).await),
        )
        .await;
        let paused = worker.execute_admitted(&store, &operation, &effects);
        tokio::pin!(paused);
        tokio::select! {
            () = adapter.checking_absence.notified() => {}
            result = &mut paused => panic!("Pause returned before the exact provider observation: {:?}", result.err()),
        }
        let waiting = store.get_sandbox(&active.id).await.unwrap().unwrap();
        assert_eq!(waiting.status, SandboxStatus::Pausing);
        assert_eq!(waiting.runtime, active.runtime);
        assert_eq!(waiting.lifecycle.home, active.lifecycle.home);
        let child = client
            .database(&database)
            .collection::<mongodb::bson::Document>("agents")
            .find_one(mongodb::bson::doc! {"_id": live.id.as_str()})
            .await
            .unwrap()
            .unwrap();
        let child_operation = child.get_document("op_lease").unwrap();
        assert_eq!(
            child_operation.get_str("op_id").unwrap(),
            operation.lease.op_id
        );
        assert_eq!(
            child_operation.get_i64("deadline_at_ms").unwrap(),
            operation.lease.deadline_at_ms
        );
        adapter.compute_absent.notify_one();
        assert!(matches!(paused.await.unwrap(), Outcome::Published));
        let paused = store.get_sandbox(&active.id).await.unwrap().unwrap();
        assert_eq!(paused.status, SandboxStatus::Paused);
        assert!(paused.runtime.is_none());
        assert_eq!(paused.retained_runtime_binding(), active.runtime.as_ref());
        assert_eq!(paused.lifecycle.home, active.lifecycle.home);
        let parked = store.get_agent(&live.id).await.unwrap().unwrap();
        assert_eq!(parked.status, AgentStatus::Paused);
        assert!(matches!(
            worker.execute_retained_pause(&store, &operation).await,
            Err(PhaseBError::CustodyLost)
        ));
        assert_eq!(
            parked.conversation.conversation_id,
            live.conversation.conversation_id
        );
        assert_eq!(
            parked.conversation.runtime_generation,
            live.conversation.runtime_generation
        );
        for agent in terminal_agents {
            assert_eq!(store.get_agent(&agent.id).await.unwrap(), Some(agent));
        }
        client.database(&database).drop().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn cancel_pause_reuses_live_runtime_and_releases_exact_hold_after_restart() {
        use crate::sandbox::worker::fenced_timeout::{
            Confirmed, Outcome, RollbackCause, TimeoutPersistence,
        };
        use layer2_core::sandbox::agent_io::{AgentCommandStore, AgentResponseStatus};
        use layer2_core::sandbox::store::AgentLogStore;
        use mongodb::bson::{doc, Document};

        let uri =
            std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable Mongo URI is required");
        let client = mongodb::Client::with_uri_str(&uri).await.unwrap();
        let database = format!("b3_pause_cancel_{}", uuid::Uuid::new_v4().simple());
        let store = Arc::new(MongoSandboxStore::open(&client, &database).await.unwrap());
        let (active, operation, live, terminal_agents) = store.admit_retained_pause_fixture().await;
        let pausing = store.get_sandbox(&active.id).await.unwrap().unwrap();
        let parked = store.get_agent(&live.id).await.unwrap().unwrap();
        let command = store
            .reserve_retained_reopen_fixture_command(&pausing, &parked)
            .await;
        let command_id = &command.receipt.envelope.command_id;
        let commands = client
            .database(&database)
            .collection::<Document>("agent_commands");
        let command_filter = doc! {"_id": command_id.as_str()};
        let held = commands
            .find_one(command_filter.clone())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(held.get_str("status").unwrap(), "admitted");
        assert_eq!(
            held.get_document("wake_after_pause")
                .unwrap()
                .get_str("admission_key")
                .unwrap(),
            operation
                .keys()
                .supervisor_operation_key("wake_after_pause")
                .as_str(),
        );
        let adapter = Arc::new(RetainedRuntimeObservation::default());
        {
            let worker = retained_worker(store.clone(), adapter.clone()).await;
            let pending = worker.execute_retained_pause(&store, &operation);
            tokio::pin!(pending);
            tokio::select! {
                () = adapter.checking_absence.notified() => {}
                result = &mut pending => panic!("Pause returned before the provider observation: {:?}", result.err()),
            }
        }
        let cause = RollbackCause::EffectRefused;
        assert_eq!(
            store
                .sandbox_phases("pausing")
                .mark_fencing_rollback(&operation, Some(cause))
                .await
                .unwrap(),
            Confirmed::Applied(cause)
        );
        let peer = mongodb::Client::with_uri_str(&uri).await.unwrap();
        let command_wake = Arc::new(tokio::sync::Notify::new());
        let mut restarted_store = MongoSandboxStore::open(&peer, &database).await.unwrap();
        restarted_store.agent_command_admitted = Some(command_wake.clone());
        let readback = Arc::new(restarted_store);
        let current = readback.get_sandbox(&active.id).await.unwrap().unwrap();
        let parked = readback.get_agent(&live.id).await.unwrap().unwrap();
        assert_eq!(parked.status, AgentStatus::Paused);
        let rollback = readback
            .read_admitted_sandbox_operation(
                &active.id,
                layer2_core::sandbox_shard_id(active.id.as_str()),
            )
            .await
            .unwrap()
            .unwrap();
        let restarted = retained_worker(readback.clone(), adapter.clone()).await;
        *adapter.cancellation_boot.lock().unwrap() = Some("b".repeat(32));
        assert!(restarted
            .fence_retained_pause_for_cancellation(&readback, &rollback, &current)
            .await
            .is_err());
        assert_eq!(
            readback.get_sandbox(&active.id).await.unwrap(),
            Some(current.clone())
        );
        assert_eq!(
            commands.find_one(command_filter.clone()).await.unwrap(),
            Some(held)
        );
        *adapter.cancellation_boot.lock().unwrap() =
            active.runtime.as_ref().unwrap().boot_id.clone();
        let replay_proof = restarted
            .fence_retained_pause_for_cancellation(&readback, &rollback, &current)
            .await
            .unwrap()
            .unwrap();
        let effects = retained_effects(
            &restarted,
            readback.clone(),
            adapter.clone(),
            Arc::new(MongoSandboxStore::retained_revive_fixture_custody(&peer, &database).await),
        )
        .await;
        assert!(matches!(
            restarted
                .execute_admitted(&readback, &rollback, &effects)
                .await
                .unwrap(),
            Outcome::RolledBack
        ));
        let restored = store.get_sandbox(&active.id).await.unwrap().unwrap();
        assert_eq!(restored.status, SandboxStatus::Active);
        assert_eq!(restored.runtime, active.runtime);
        assert_eq!(restored.lifecycle.home, active.lifecycle.home);
        let ready = readback.get_agent(&live.id).await.unwrap().unwrap();
        assert_eq!(ready.status, AgentStatus::Ready);
        assert_eq!(
            ready.conversation.conversation_id,
            live.conversation.conversation_id
        );
        assert_eq!(
            ready.conversation.runtime_generation,
            live.conversation.runtime_generation
        );
        assert_eq!(
            ready.conversation.last_seq,
            parked.conversation.last_seq + 1
        );
        let released = readback.get_command(command_id).await.unwrap().unwrap();
        assert_eq!(released.status, AgentResponseStatus::Queued);
        assert_eq!(released.receipt, command.receipt);
        assert_eq!(released.queue_deadline, command.queue_deadline);
        assert_eq!(released.work, command.work);
        assert_eq!(released.revision, command.revision + 1);
        let row = commands.find_one(command_filter).await.unwrap().unwrap();
        assert_eq!(row.get_str("status").unwrap(), "queued");
        assert!(row.get("wake_after_pause").is_none());
        tokio::time::timeout(Duration::from_secs(1), command_wake.notified())
            .await
            .expect("confirmed Pause cancellation wakes the command scheduler");
        let log = readback.agent_log(&live.id, 0, 20).await.unwrap();
        assert_eq!(log.len() as u64, live.conversation.last_seq + 2);
        assert_eq!(
            restarted
                .publish_cancelled_retained_pause(
                    &readback,
                    &rollback,
                    replay_proof,
                    cause,
                    &restored.updated_at,
                )
                .await
                .unwrap(),
            Confirmed::Replayed(())
        );
        assert_eq!(readback.agent_log(&live.id, 0, 20).await.unwrap(), log);
        assert_eq!(
            readback.get_sandbox(&active.id).await.unwrap(),
            Some(restored)
        );
        assert_eq!(
            readback.get_command(command_id).await.unwrap(),
            Some(released)
        );
        for agent in terminal_agents {
            assert_eq!(readback.get_agent(&agent.id).await.unwrap(), Some(agent));
        }
        let permit = adapter.fenced_permit.lock().unwrap().clone().unwrap();
        assert_eq!(
            permit.operation_id,
            operation
                .keys()
                .supervisor_operation_key("pause.suspend")
                .as_str()
        );
        client.database(&database).drop().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn revive_timeout_fences_before_failing_wake_command() {
        use crate::sandbox::worker::credential_rotation::CredentialIssuanceFence;
        use crate::sandbox::worker::fenced_timeout::{
            Confirmed, RollbackCause, TimeoutPersistence,
        };
        use crate::sandbox::{CredentialIssuance, IssuanceIdentity, IssuanceState};
        use layer2_core::sandbox::agent_io::{
            AgentCommandStore, AgentResponseStatus, CommandFailureCode,
        };
        use mongodb::bson::{doc, Document};

        let uri =
            std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable Mongo URI is required");
        let client = mongodb::Client::with_uri_str(&uri).await.unwrap();
        let database = format!("b3_revive_timeout_{}", uuid::Uuid::new_v4().simple());
        let store = Arc::new(MongoSandboxStore::open(&client, &database).await.unwrap());
        let custody = MongoSandboxStore::retained_revive_fixture_custody(&client, &database).await;
        let peer_client = mongodb::Client::with_uri_str(&uri).await.unwrap();
        let peer = MongoSandboxStore::open(&peer_client, &database)
            .await
            .unwrap();
        let at = layer2_core::now_rfc3339();
        let followup_image = format!("ghcr.io/fixture/runtime@sha256:{}", "c".repeat(64));
        let (reviving, agents) = store
            .admit_retained_reopen_slots(&at, &followup_image, Some(&at))
            .await;
        let agent = &agents[0];
        let command = store
            .reserve_retained_reopen_fixture_command(&reviving, agent)
            .await;
        let lease = reviving.operation_lease().unwrap();
        let command_id = &command.receipt.envelope.command_id;
        let phases = store.sandbox_phases("reviving");
        let shard = layer2_core::sandbox_shard_id(reviving.id.as_str());
        let operation = store
            .read_admitted_sandbox_operation(&reviving.id, shard)
            .await
            .unwrap()
            .unwrap();
        let mint = CredentialIssuance {
            operation_id: operation.keys().credential_issuance_key().to_string(),
            sandbox_id: reviving.id.clone(),
            owner: reviving.owner.clone(),
            generation: reviving.credential.next_generation().unwrap(),
            identity: IssuanceIdentity::Prepared {
                provider_identity: "a".repeat(64),
                request_digest: "b".repeat(64),
            },
            owner_authority: None,
            original_holder: operation.lease.owner_member.clone(),
            original_fence: operation.lease.originating_fence(),
            created_at: at.clone(),
            next_check_at: at.clone(),
            state: IssuanceState::Unknown,
        };
        assert!(custody
            .reserve_issued_credential(
                &reviving,
                CredentialIssuanceFence::Revive(&operation),
                &mint
            )
            .await
            .unwrap());
        let debts = client
            .database(&database)
            .collection::<Document>("outbox_debts");
        let debt_key = operation
            .keys()
            .compensation_debt_key(layer2_core::CompensationDebtKind::CredentialRevoke);
        let debt_filter = doc! {"_id": &debt_key};
        let adapter = Arc::new(RetainedRuntimeObservation::default());
        let source = crate::sandbox::runtime_attachment::retained_runtime_request(
            &reviving,
            reviving.retained_runtime_binding().unwrap(),
            "test",
        )
        .unwrap();
        let resume_key = operation.keys().supervisor_operation_key("revive.resume");
        let permit = adapter
            .prepare_runtime_transition(
                &source,
                resume_key.as_str(),
                layer3_adapter::RuntimeTransitionAction::Resume,
            )
            .await
            .unwrap();
        assert_eq!(
            store
                .retained_transition_permit(&operation, &reviving, Some(&permit))
                .await
                .unwrap(),
            Confirmed::Applied(Some(permit.clone()))
        );

        let now_ms = phases.server_time_ms().await.unwrap();
        let sandboxes = client
            .database(&database)
            .collection::<Document>("sandboxes");
        let deadline = sandboxes
            .update_one(
                doc! {"_id": reviving.id.as_str(), "op_lease.op_id": &lease.op_id},
                doc! {"$set": {"op_lease.deadline_at_ms": now_ms - 1}},
            )
            .await
            .unwrap();
        assert_eq!(deadline.modified_count, 1);
        let operation = store
            .read_admitted_sandbox_operation(&reviving.id, shard)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            phases
                .mark_fencing_rollback(&operation, Some(RollbackCause::Deadline))
                .await
                .unwrap(),
            Confirmed::Applied(RollbackCause::Deadline)
        );
        let rollback = peer
            .read_admitted_sandbox_operation(&reviving.id, shard)
            .await
            .unwrap()
            .unwrap();
        let current = peer.get_sandbox(&reviving.id).await.unwrap().unwrap();
        let (starting, startup) = store
            .seed_retained_starting_agent_fixture(&current, &at)
            .await;
        let starting_rows = client.database(&database).collection::<Document>("agents");
        let starting_filter = doc! {"_id": starting.id.as_str()};
        starting_rows
            .update_one(
                starting_filter.clone(),
                doc! {"$set": {"record.conversation.active_turn": 1_i64}},
            )
            .await
            .unwrap();
        let worker = retained_worker(store.clone(), adapter.clone()).await;
        let publish = || async {
            let receipt = worker
                .fence_retained_revive_for_rollback(&store, &rollback, &current)
                .await
                .unwrap()
                .expect("exact retained runtime has no compute");
            receipt
                .publish(&store, &custody, &rollback, RollbackCause::Deadline, &at)
                .await
        };
        let publication = publish();
        tokio::pin!(publication);
        tokio::time::timeout(Duration::from_secs(4), async {
            tokio::select! {
                () = adapter.checking_absence.notified() => {}
                result = &mut publication => panic!("rollback published ahead of provider proof: {result:?}"),
            }
            assert_eq!(*adapter.fenced_permit.lock().unwrap(), Some(permit));
            let absence_request = adapter.absence_request.lock().unwrap().clone().unwrap();
            assert_eq!(absence_request.handle, source.handle);
            assert_eq!(absence_request.generation, source.generation);
            assert_eq!(
                absence_request.spec.home_volume.as_ref().unwrap().identity().unwrap(),
                reviving.retained_home_recovery().unwrap().home_identity,
            );
            let waiting = peer.get_sandbox(&reviving.id).await.unwrap().unwrap();
            assert_eq!(waiting.status, SandboxStatus::Reviving);
            assert_eq!(waiting.pending_followup_update(), Some(followup_image.as_str()));
            assert_eq!(peer.get_command(command_id).await.unwrap().as_ref(), Some(&command));
            assert!(debts.find_one(debt_filter.clone()).await.unwrap().is_none());
            adapter.compute_absent.notify_one();
            assert!(matches!(publication.await, Err(SandboxStoreError::Conflict)));
        })
        .await
        .expect("provider proof must arrive within the admitted lease");

        assert_eq!(
            peer.get_sandbox(&reviving.id).await.unwrap().as_ref(),
            Some(&current)
        );
        assert_eq!(
            peer.get_command(command_id).await.unwrap().as_ref(),
            Some(&command)
        );
        assert!(debts.find_one(debt_filter.clone()).await.unwrap().is_none());
        starting_rows
            .update_one(
                starting_filter.clone(),
                doc! {
                    "$unset": {"record.conversation.active_turn": ""},
                    "$set": {"record.conversation.turn_timeout": {"version": 1_i64}},
                },
            )
            .await
            .unwrap();
        adapter.compute_absent.notify_one();
        assert!(matches!(publish().await, Err(SandboxStoreError::Conflict)));
        assert_eq!(
            peer.get_sandbox(&reviving.id).await.unwrap().as_ref(),
            Some(&current)
        );
        assert_eq!(
            peer.get_command(command_id).await.unwrap().as_ref(),
            Some(&command)
        );
        assert!(debts.find_one(debt_filter.clone()).await.unwrap().is_none());

        starting_rows
            .update_one(
                starting_filter.clone(),
                doc! {
                    "$unset": {"record.conversation.turn_timeout": ""},
                },
            )
            .await
            .unwrap();
        adapter.compute_absent.notify_one();
        assert_eq!(publish().await.unwrap(), Confirmed::Applied(()));
        let waiting_agent = starting_rows
            .find_one(starting_filter)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(waiting_agent.get_document("op_lease").unwrap(), &startup);
        assert_eq!(peer.get_agent(&starting.id).await.unwrap(), Some(starting));

        let paused = peer.get_sandbox(&reviving.id).await.unwrap().unwrap();
        assert_eq!(paused.status, SandboxStatus::Paused);
        assert!(paused.runtime.is_none());
        assert!(paused.pending_followup_update().is_none());
        assert_eq!(
            paused.retained_runtime_binding(),
            reviving.retained_runtime_binding()
        );
        assert_eq!(paused.lifecycle.home, reviving.lifecycle.home);
        assert_eq!(paused.credential.key_generation, mint.generation);
        assert_eq!(paused.credential.current, reviving.credential.current);
        let debt = debts.find_one(debt_filter).await.unwrap().unwrap();
        assert_eq!(debt.get_str("status").unwrap(), "pending");
        let targets = debt
            .get_document("payload")
            .unwrap()
            .get_array("targets")
            .unwrap();
        let [mongodb::bson::Bson::Document(target)] = targets.as_slice() else {
            panic!("expected the original mint as the sole compensation target");
        };
        assert_eq!(target.get_str("kind").unwrap(), "mint");
        assert_eq!(target.get_str("mint_op_id").unwrap(), mint.operation_id);
        assert_eq!(target.get_str("provider_identity").unwrap(), "a".repeat(64));
        assert_eq!(target.get_str("request_digest").unwrap(), "b".repeat(64));
        let persisted = peer.get_agent(&agent.id).await.unwrap().unwrap();
        assert_eq!(persisted.status, AgentStatus::Paused);
        assert_eq!(persisted.conversation, agent.conversation);
        let failed = peer.get_command(command_id).await.unwrap().unwrap();
        assert_eq!(failed.receipt, command.receipt);
        assert_eq!(failed.status, AgentResponseStatus::Failed);
        assert_eq!(failed.revision, command.revision + 1);
        assert_eq!(
            failed.work.failure.unwrap().code,
            CommandFailureCode::SandboxReviveTimeout
        );
        client.database(&database).drop().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn b3_late_batch_c_loses_to_same_fence_rollback() {
        use crate::sandbox::worker::fenced_timeout::{
            Confirmed, RollbackCause, TimeoutPersistence,
        };
        use layer2_core::sandbox::agent_io::{
            AgentCommandStore, AgentResponseStatus, CommandFailureCode,
        };
        use layer2_core::sandbox::lifecycle::OpExecPhase;
        use layer3_adapter::wire::v4::RuntimeIdentity;
        use mongodb::bson::{doc, Bson, Document};

        let uri =
            std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable Mongo URI is required");
        let client = mongodb::Client::with_uri_str(&uri).await.unwrap();
        let database = format!("b3_late_batch_{}", uuid::Uuid::new_v4().simple());
        let store = Arc::new(MongoSandboxStore::open(&client, &database).await.unwrap());
        let custody = MongoSandboxStore::retained_revive_fixture_custody(&client, &database).await;
        let second_client = mongodb::Client::with_uri_str(&uri).await.unwrap();
        let peer = MongoSandboxStore::open(&second_client, &database)
            .await
            .unwrap();
        let at = layer2_core::now_rfc3339();
        let (reviving, lease, agent, command, tombstones) = store.admit_reopen_fixture(&at).await;
        let ctx = peer
            .read_admitted_sandbox_operation(
                &reviving.id,
                layer2_core::sandbox_shard_id(reviving.id.as_str()),
            )
            .await
            .unwrap()
            .unwrap();
        let home = reviving.retained_home_recovery().unwrap();
        let binding = reviving.retained_runtime_binding().unwrap();
        let runtime = RuntimeIdentity {
            sandbox_id: reviving.id.to_string(),
            generation: ctx.runtime_generation,
            home_identity: home.home_identity.clone(),
            boot_id: "b".repeat(32),
        };
        let handle = RuntimeHandle::new(binding.runtime_id.clone());
        let [tombstone] = tombstones.as_slice() else {
            panic!("the admitted fixture must retain exactly one directory tombstone");
        };
        let entry = mongodb::bson::serialize_to_document(tombstone).unwrap();
        let sandboxes = client
            .database(&database)
            .collection::<Document>("sandboxes");
        let filter = doc! {"_id": reviving.id.as_str()};
        let provider = Arc::new(RetainedRuntimeObservation {
            active_successor: Some(ctx.runtime_generation),
            ..Default::default()
        });
        let source = crate::sandbox::runtime_attachment::retained_runtime_request(
            &reviving, binding, "test",
        )
        .unwrap();
        let resume_key = ctx.keys().supervisor_operation_key("revive.resume");
        let resume = provider
            .prepare_runtime_transition(
                &source,
                resume_key.as_str(),
                layer3_adapter::RuntimeTransitionAction::Resume,
            )
            .await
            .unwrap();
        assert_eq!(
            store
                .retained_transition_permit(&ctx, &reviving, Some(&resume))
                .await
                .unwrap(),
            Confirmed::Applied(Some(resume.clone()))
        );

        let adapter = Arc::new(SandboxWorker::retained_reopen_fixture_runtime(
            runtime.clone(),
            false,
        ));
        let worker = retained_worker(store.clone(), adapter.clone()).await;
        let phases = peer.sandbox_phases("reviving");
        let now_ms = phases.server_time_ms().await.unwrap();
        let observed = adapter.status().unwrap();
        let batch = SandboxWorker::retained_reopen_fixture_batch(
            &lease, runtime, &agent, tombstones, now_ms,
        );
        let (result, rollback) = tokio::time::timeout(Duration::from_secs(10), async {
            tokio::join!(
                worker
                    .dispatch_retained_reopen(&store, &ctx, &reviving, &handle, &observed, batch,),
                adapter.before_releasing_reply(
                    phases.mark_fencing_rollback(&ctx, Some(RollbackCause::EffectRefused)),
                )
            )
        })
        .await
        .expect("the receiver must hold the successful batch until R1 commits");
        assert!(matches!(
            rollback.unwrap(),
            Confirmed::Applied(RollbackCause::EffectRefused)
        ));
        assert_eq!(
            result
                .unwrap()
                .publish(&store, &ctx, now_ms, &at)
                .await
                .unwrap(),
            Confirmed::Superseded
        );
        let fenced = peer
            .read_admitted_sandbox_operation(
                &reviving.id,
                layer2_core::sandbox_shard_id(reviving.id.as_str()),
            )
            .await
            .unwrap()
            .unwrap();
        assert_eq!(fenced.lease.op_fence, ctx.lease.op_fence);
        assert_eq!(fenced.lease.phase, OpExecPhase::FencingRollback);
        assert_eq!(
            peer.get_agent(&agent.id).await.unwrap().as_ref(),
            Some(&agent)
        );
        let command_id = &command.receipt.envelope.command_id;
        assert_eq!(
            peer.get_command(command_id).await.unwrap().as_ref(),
            Some(&command)
        );
        let row = sandboxes.find_one(filter.clone()).await.unwrap().unwrap();
        assert_eq!(
            row.get_array("pending_dir_tombstones").unwrap(),
            &[Bson::Document(entry.clone())],
        );

        let current = peer.get_sandbox(&reviving.id).await.unwrap().unwrap();
        let rollback_worker = retained_worker(store.clone(), provider.clone()).await;
        let prove = rollback_worker.fence_retained_revive_for_rollback(&store, &fenced, &current);
        tokio::pin!(prove);
        let receipt = tokio::time::timeout(Duration::from_secs(4), async {
            tokio::select! {
                () = provider.checking_absence.notified() => {}
                _ = &mut prove => panic!("rollback returned ahead of successor Pod absence"),
            }
            assert_eq!(*provider.fenced_permit.lock().unwrap(), Some(resume));
            assert_eq!(
                *provider.suspended_generation.lock().unwrap(),
                Some(ctx.runtime_generation)
            );
            provider.compute_absent.notify_one();
            prove.await.unwrap().unwrap()
        })
        .await
        .expect("the revived generation must be fenced and suspended");
        assert_eq!(
            receipt
                .publish(&store, &custody, &fenced, RollbackCause::EffectRefused, &at)
                .await
                .unwrap(),
            Confirmed::Applied(())
        );
        let paused = peer.get_sandbox(&reviving.id).await.unwrap().unwrap();
        assert_eq!(paused.status, SandboxStatus::Paused);
        assert!(paused.runtime.is_none());
        assert_eq!(paused.lifecycle.home, reviving.lifecycle.home);
        let retained = paused.retained_runtime_binding().unwrap();
        assert_eq!(retained.runtime_id, binding.runtime_id);
        assert_eq!(retained.provision_generation, Some(ctx.runtime_generation));
        assert!(retained.boot_id.is_none());
        assert_eq!(peer.get_agent(&agent.id).await.unwrap(), Some(agent));
        let failed = peer.get_command(command_id).await.unwrap().unwrap();
        assert_eq!(failed.receipt, command.receipt);
        assert_eq!(failed.revision, command.revision + 1);
        assert_eq!(failed.status, AgentResponseStatus::Failed);
        assert_eq!(
            failed.work.failure.unwrap().code,
            CommandFailureCode::RuntimeUnavailable
        );
        let row = sandboxes.find_one(filter).await.unwrap().unwrap();
        assert_eq!(
            row.get_array("pending_dir_tombstones").unwrap(),
            &[Bson::Document(entry)],
        );
        client.database(&database).drop().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn old_tombstone_cannot_remove_recreated_directory() {
        use crate::sandbox::worker::fenced_timeout::Confirmed;
        use layer3_adapter::wire::v4::{RetainedDirectoryTombstone, RuntimeIdentity};
        use mongodb::bson::{doc, Bson, Document};

        let uri =
            std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable Mongo URI is required");
        let client = mongodb::Client::with_uri_str(&uri).await.unwrap();
        let database = format!("b3_recreated_directory_{}", uuid::Uuid::new_v4().simple());
        let store = Arc::new(MongoSandboxStore::open(&client, &database).await.unwrap());
        let reader = mongodb::Client::with_uri_str(&uri).await.unwrap();
        let rows = reader
            .database(&database)
            .collection::<Document>("sandboxes");
        let at = layer2_core::now_rfc3339();
        let (reviving, lease, agent, _, tombstones) = store.admit_reopen_fixture(&at).await;
        let shard = layer2_core::sandbox_shard_id(reviving.id.as_str());
        let ctx = store
            .read_admitted_sandbox_operation(&reviving.id, shard)
            .await
            .unwrap()
            .unwrap();
        let source = reviving.retained_runtime_binding().unwrap();
        let handle = RuntimeHandle::new(source.runtime_id.clone());
        let home_identity = reviving
            .retained_home_recovery()
            .unwrap()
            .home_identity
            .clone();
        let [old] = tombstones.as_slice() else {
            panic!("the admitted fixture must retain exactly one directory tombstone");
        };
        let replacement = RetainedDirectoryTombstone {
            incarnation_id: "wks_new_incarnation".into(),
            ..old.clone()
        };
        let old_row = mongodb::bson::serialize_to_document(old).unwrap();
        let replacement_row = mongodb::bson::serialize_to_document(&replacement).unwrap();
        let row_id = doc! {"_id": reviving.id.as_str()};
        let runtime = RuntimeIdentity {
            sandbox_id: reviving.id.to_string(),
            generation: ctx.runtime_generation,
            home_identity,
            boot_id: "b".repeat(32),
        };
        let now_ms = store
            .sandbox_phases("reviving")
            .server_time_ms()
            .await
            .unwrap();
        let batch = SandboxWorker::retained_reopen_fixture_batch(
            &lease,
            runtime.clone(),
            &agent,
            tombstones,
            now_ms,
        );
        let adapter = Arc::new(SandboxWorker::retained_reopen_fixture_runtime(
            runtime, false,
        ));
        let worker = retained_worker(store.clone(), adapter.clone()).await;
        let observed = adapter.status().unwrap();
        let (batch, ()) = tokio::time::timeout(Duration::from_secs(4), async {
            tokio::join!(
                worker.dispatch_retained_reopen(&store, &ctx, &reviving, &handle, &observed, batch),
                adapter.before_releasing_reply(async {
                    let row = rows.find_one(row_id.clone()).await.unwrap().unwrap();
                    let dispatch = row.get_document("op_revive_dispatch").unwrap();
                    assert_eq!(
                        dispatch.get_array("tombstones").unwrap(),
                        &[Bson::Document(old_row)]
                    );
                    let updated = rows
                        .update_one(
                            row_id.clone(),
                            doc! {"$push": {"pending_dir_tombstones": &replacement_row}},
                        )
                        .await
                        .unwrap();
                    assert_eq!(updated.modified_count, 1);
                })
            )
        })
        .await
        .expect("the original acknowledgement must arrive after the new incarnation is recorded");
        assert_eq!(
            batch
                .unwrap()
                .publish(&store, &ctx, now_ms, &at)
                .await
                .unwrap(),
            Confirmed::Applied(())
        );
        let row = rows.find_one(row_id).await.unwrap().unwrap();
        assert_eq!(row.get_str("status").unwrap(), "active");
        assert_eq!(
            row.get_array("pending_dir_tombstones").unwrap(),
            &[Bson::Document(replacement_row)],
        );
        client.database(&database).drop().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn one_bad_conversation_two_ready_same_history() {
        verify_mixed_reopen(0).await;
        verify_mixed_reopen(1).await;
    }

    async fn verify_mixed_reopen(failed_index: usize) {
        use crate::sandbox::worker::fenced_timeout::Confirmed;
        use crate::sandbox::worker::lifecycle::reopen_owned::{
            ReopenAttempt, ReopenAuthority, RetainedReopenBatch,
        };
        use layer2_core::sandbox::store::{AgentLogStore, AgentMessageCheckpoint};
        use layer2_core::sandbox::{AgentLogKind, AgentUpdateOutcome};
        use layer3_adapter::wire::v4::{
            AgentProcessPlan, CredentialPlan, ReopenAgent, RuntimeIdentity,
        };
        use layer3_adapter::{
            AgentSlot, ConversationId, RuntimeCredential, RuntimeOutputSource, RuntimeStatus,
        };
        use mongodb::bson::{doc, Document};

        let uri =
            std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable Mongo URI is required");
        let client = mongodb::Client::with_uri_str(&uri).await.unwrap();
        let database = format!("b3_reopen_slots_{}", uuid::Uuid::new_v4().simple());
        let store = Arc::new(MongoSandboxStore::open(&client, &database).await.unwrap());
        let reader = mongodb::Client::with_uri_str(&uri).await.unwrap();
        let peer = MongoSandboxStore::open(&reader, &database).await.unwrap();
        let at = layer2_core::now_rfc3339();
        let followup_image = format!("ghcr.io/fixture/runtime@sha256:{}", "c".repeat(64));
        let (reviving, agents) = store
            .admit_retained_reopen_slots(&at, &followup_image, None)
            .await;
        assert_eq!(
            reviving.pending_followup_update(),
            Some(followup_image.as_str())
        );
        let agent_rows = reader.database(&database).collection::<Document>("agents");
        let first = &agents[0];
        let stream_id = uuid::Uuid::new_v4().to_string();
        let conversation_id = first.conversation.conversation_id.clone().unwrap();
        let checkpoint = AgentMessageCheckpoint {
            version: 1,
            update_id: uuid::Uuid::new_v4().to_string(),
            update_fingerprint: "a".repeat(64),
            native_conversation_id: conversation_id.clone(),
            runtime_generation: first.conversation.runtime_generation.unwrap(),
            active_turn: first.conversation.active_turn,
            after_seq: first.conversation.last_seq,
            assembly: Default::default(),
            outcome: AgentUpdateOutcome {
                appended: Vec::new(),
                turn_closed: false,
            },
            output: Some(RuntimeOutputSource {
                stream_id: stream_id.clone(),
                cursor: 7,
                native_conversation_id: conversation_id,
                payload_sha256: "a".repeat(64),
            }),
        };
        checkpoint.validate().unwrap();
        let saved = agent_rows.update_one(
            doc! {"_id": first.id.as_str()},
            doc! {"$set": {"agent_message_checkpoint": mongodb::bson::serialize_to_document(&checkpoint).unwrap()}},
        ).await.unwrap();
        assert_eq!(saved.matched_count, 1);
        for agent in &agents {
            let prior_attachment = doc! {
                "version": 1_i64,
                "runtime_id": &reviving.retained_runtime_binding().unwrap().runtime_id,
                "provision_generation": 1_i64,
                "boot_id": "a".repeat(32),
                "rt_op_id": "fixture-previous-reopen",
                "authority_fence": 1_i64,
                "conversation_id": agent.conversation.conversation_id.as_deref().unwrap(),
                "conversation_generation": 1_i64,
                "stream_id": mongodb::bson::Bson::Null,
            };
            assert_eq!(
                agent_rows
                    .update_one(
                        doc! {"_id": agent.id.as_str()},
                        doc! {"$set": {"runtime_attachment": prior_attachment}},
                    )
                    .await
                    .unwrap()
                    .matched_count,
                1
            );
        }
        let bad = &agents[failed_index].id;
        let mut original_logs = Vec::with_capacity(agents.len());
        for agent in &agents {
            let log = peer.agent_log(&agent.id, 0, 10).await.unwrap();
            assert_eq!(log.len(), 2);
            original_logs.push(log);
        }
        let ctx = store
            .read_admitted_sandbox_operation(
                &reviving.id,
                layer2_core::sandbox_shard_id(reviving.id.as_str()),
            )
            .await
            .unwrap()
            .unwrap();
        let source = reviving.retained_runtime_binding().unwrap();
        assert_ne!(runtime_image(), source.runtime_version);
        let runtime = RuntimeIdentity {
            sandbox_id: reviving.id.to_string(),
            generation: ctx.runtime_generation,
            home_identity: reviving
                .retained_home_recovery()
                .unwrap()
                .home_identity
                .clone(),
            boot_id: "b".repeat(32),
        };
        let observed: RuntimeStatus = serde_json::from_value(serde_json::json!({
            "sandbox_id": runtime.sandbox_id,
            "generation": runtime.generation,
            "home_identity": runtime.home_identity,
            "boot_id": runtime.boot_id,
            "installation_ready": true,
            "credential_ready": true,
            "restore_pending": false,
            "agent_processes": 0,
        }))
        .unwrap();
        let slots = agents
            .iter()
            .map(|agent| {
                (
                    agent,
                    ReopenAgent {
                        agent_id: AgentSlot::new(agent.id.to_string()),
                        conversation_id: ConversationId::new(
                            agent.conversation.conversation_id.as_deref().unwrap(),
                        ),
                        cwd: format!("/home/test/work/{}", agent.id),
                        home: format!("/home/test/agent/{}", agent.id),
                        launch: AgentProcessPlan {
                            program: "fixture-agent".into(),
                            args: Vec::new(),
                            env: Default::default(),
                        },
                    },
                )
            })
            .collect();
        let now_ms = store
            .sandbox_phases("reviving")
            .server_time_ms()
            .await
            .unwrap();
        let batch = RetainedReopenBatch::new(
            ReopenAuthority {
                lease: &ctx.lease,
                originating_fence: ctx.lease.originating_fence(),
                owner_epoch: ctx.owner_epoch,
                runtime,
                attempt: ReopenAttempt::Revive,
                now_ms,
            },
            CredentialPlan {
                value: RuntimeCredential::new(""),
                custody_generation: None,
                github_route: None,
            },
            Vec::new(),
            slots,
        )
        .unwrap();
        let batch_operation = batch.request().request.rt_op_id.clone();
        let batch_authority = i64::try_from(batch.request().authority_fence).unwrap();
        let adapter = Arc::new(RetainedRuntimeObservation {
            failed_reopen_slot: Some(bad.clone()),
            reopen_runtime: Some(observed.clone()),
            expected_resume_image: Some(source.runtime_version.clone()),
            ..Default::default()
        });
        let worker = retained_worker(store.clone(), adapter).await;
        let (handle, resumed) = worker
            .resume_retained_sandbox(
                &store,
                &ctx,
                &reviving,
                &source.runtime_version,
                ctx.runtime_generation,
                None,
            )
            .await
            .unwrap();
        assert_eq!(resumed, observed);
        let result = worker
            .dispatch_retained_reopen(&store, &ctx, &reviving, &handle, &resumed, batch)
            .await
            .unwrap()
            .publish(&store, &ctx, now_ms, &at)
            .await
            .unwrap();
        assert_eq!(result, Confirmed::Applied(()));
        let active = peer.get_sandbox(&reviving.id).await.unwrap().unwrap();
        assert_eq!(active.status, SandboxStatus::Active);
        assert_eq!(
            active.pending_followup_update(),
            Some(followup_image.as_str())
        );
        assert!(active.runtime_update_request().is_none());
        let runtime = active.runtime.as_ref().unwrap();
        assert_eq!(runtime.runtime_version, source.runtime_version);
        assert_eq!(runtime.provision_generation, Some(ctx.runtime_generation));
        assert_eq!(active.lifecycle.home, reviving.lifecycle.home);
        for (original, original_log) in agents.iter().zip(&original_logs) {
            let published = peer.get_agent(&original.id).await.unwrap().unwrap();
            let authority = agent_rows
                .find_one(doc! {"_id": original.id.as_str()})
                .await
                .unwrap()
                .unwrap();
            let status = if &original.id == bad {
                assert!(!authority.contains_key("runtime_attachment"));
                assert_eq!(published.failure.unwrap().class, "conversation_unavailable");
                assert_eq!(
                    published.conversation.runtime_generation,
                    original.conversation.runtime_generation
                );
                AgentStatus::Failed
            } else {
                let generation = i64::try_from(ctx.runtime_generation).unwrap();
                assert_eq!(
                    authority.get_document("runtime_attachment").unwrap(),
                    &doc! {
                        "version": 1_i64,
                        "runtime_id": &runtime.runtime_id,
                        "provision_generation": generation,
                        "boot_id": runtime.boot_id.as_deref().unwrap(),
                        "rt_op_id": &batch_operation,
                        "authority_fence": batch_authority,
                        "conversation_id": original.conversation.conversation_id.as_deref().unwrap(),
                        "conversation_generation": generation,
                        "stream_id": (original.id == first.id).then_some(stream_id.as_str()),
                    }
                );
                assert!(published.failure.is_none());
                assert_eq!(
                    published.conversation.runtime_generation,
                    Some(ctx.runtime_generation)
                );
                AgentStatus::Ready
            };
            assert_eq!(published.status, status);
            assert_eq!(
                published.conversation.conversation_id,
                original.conversation.conversation_id
            );
            let logs = peer.agent_log(&original.id, 0, 10).await.unwrap();
            assert!(logs.starts_with(original_log));
            let appended = &logs[original_log.len()..];
            if status == AgentStatus::Ready {
                assert_eq!(appended.len(), 2);
                assert_eq!(appended[0].seq, original.conversation.last_seq + 1);
                assert_eq!(
                    appended[0].kind,
                    AgentLogKind::ConversationOpened {
                        conversation_id: original.conversation.conversation_id.clone().unwrap(),
                        runtime_generation: ctx.runtime_generation,
                    }
                );
            } else {
                assert_eq!(appended.len(), 1);
            }
            let status_entry = appended.last().unwrap();
            assert_eq!(
                status_entry.kind,
                AgentLogKind::StatusChanged {
                    from: AgentStatus::Paused,
                    to: status
                }
            );
            assert_eq!(published.conversation.last_seq, status_entry.seq);
        }
        client.database(&database).drop().await.unwrap();
    }
}

#[tokio::test]
async fn reopened_agent_settlement_rechecks_promptly_without_duplicate_runtime_work() {
    for delay in [1, 60] {
        let harness = Harness::new_with_retry_delay(
            Vec::new(),
            0,
            Duration::from_secs(60),
            Duration::from_secs(delay),
        )
        .await;
        let created = harness.create().await;
        let now = start_time(&created);
        harness.drive_active(&created.id, now).await;
        let mut agent = ready_agent(&created, now);
        agent.hydrate_operation_lease(Some(
            ActiveOpLease::successor(
                None,
                "fixture-reconnect".into(),
                MajorOpKind::RestartAgent,
                "fixture-worker".into(),
                i64::try_from(
                    now.duration_since(SystemTime::UNIX_EPOCH)
                        .unwrap()
                        .as_millis(),
                )
                .unwrap(),
            )
            .unwrap(),
        ));
        harness.store.create_agent(agent.clone()).await.unwrap();
        let queue_at = now + Duration::from_secs(1);
        admit_revive_fixture(&harness, &created.id, queue_at).await;
        let requests = harness.backend.requests().await;

        harness.run(&created.id, queue_at).await;
        let retry = harness.stored(&created.id).await;
        let retry_at = queue_at + Duration::from_secs(delay.min(5));
        assert_eq!(retry.work.ready_at, rfc3339_at(retry_at));
        assert!(retry.work.lease.is_none());
        assert_eq!(
            harness.store.get_agent(&agent.id).await.unwrap(),
            Some(agent.clone())
        );
        assert_eq!(harness.backend.requests().await, requests);
        assert!(!harness.worker.run_one(&created.id, queue_at).await.unwrap());

        let revision = agent.revision;
        agent.hydrate_operation_lease(None);
        agent.revision += 1;
        harness.store.save_agent(revision, agent).await.unwrap();
        harness.run(&created.id, retry_at).await;
        harness.run(&created.id, retry_at).await;
        assert_eq!(
            harness.stored(&created.id).await.status,
            SandboxStatus::Active
        );
        assert_eq!(harness.backend.requests().await, requests);
    }
}

#[tokio::test]
async fn revived_worker_delivers_each_queued_message_once_then_publishes_active() {
    let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
    let created = harness.create().await;
    let now = start_time(&created);
    harness.drive_active(&created.id, now).await;
    let agent = ready_agent(&created, now);
    harness.store.create_agent(agent.clone()).await.unwrap();
    let queue_at = now + Duration::from_secs(1);
    admit_revive_fixture(&harness, &created.id, queue_at).await;

    let inputs = Arc::new(Mutex::new(Vec::new()));
    let captured = inputs.clone();
    let input = ConversationInputSender::spawn(4, move |input| {
        captured.lock().unwrap().push(input);
        async { Ok(()) }
    });
    let (updates, receiver) = tokio::sync::mpsc::channel(4);
    let attachment = harness
        .registry
        .attach(
            agent.id.clone(),
            agent.conversation.conversation_id.clone().unwrap(),
            agent.conversation.runtime_generation.unwrap(),
            agent.work.next_fence,
            layer2_core::RuntimeCapabilities::new([RuntimeCapability::Conversation]),
            input,
            receiver,
            DurableAgentUpdateRecorder::new(harness.store.clone()),
        )
        .unwrap();
    harness.registry.publish_and_activate(&attachment).unwrap();
    let operations = AgentOperationService::new(harness.store.clone(), harness.registry.clone());
    assert!(matches!(
        operations
            .send_message(
                &caller("owner", [Capability::UseOwnSandboxes]),
                &agent.id,
                "queued during revive".into(),
            )
            .await
            .unwrap(),
        AgentMessageOutcome::Queued { .. }
    ));

    harness.run(&created.id, queue_at).await;
    let dispatched = harness.store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(dispatched.status, AgentStatus::Working);
    assert_eq!(
        dispatched.conversation.queued_messages[0].state,
        QueuedMessageState::Delivered
    );
    assert!(matches!(
        inputs.lock().unwrap().as_slice(),
        [ConversationInput::RecoverablePrompt { .. }]
    ));

    DurableAgentUpdateRecorder::new(harness.store.clone())
        .record_update(
            &agent.id,
            dispatched.conversation.runtime_generation.unwrap(),
            &mut AgentMessageAssembly::default(),
            &ConversationUpdate::TurnEnded(PromptResponse::new(TurnStopReason::EndTurn)),
            rfc3339_at(queue_at + Duration::from_secs(1)),
        )
        .await
        .unwrap();
    drop(updates);

    harness
        .run(&created.id, queue_at + Duration::from_secs(2))
        .await;
    let pruned = harness.store.get_agent(&agent.id).await.unwrap().unwrap();
    assert!(pruned.conversation.queued_messages.is_empty());
    let published = harness.stored(&created.id).await;
    assert_eq!(published.status, SandboxStatus::Active);
    assert!(published.in_flight_operation().is_none());
    let settled = published.operation_lease().unwrap();
    assert_eq!(settled.op_kind, MajorOpKind::ReviveSandbox);
    assert_eq!(settled.phase, OpExecPhase::Executing);
    assert_eq!(
        harness.stored(&created.id).await.status,
        SandboxStatus::Active
    );
    assert_eq!(inputs.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn restarted_worker_retires_an_abandoned_queue_fence_without_resending() {
    let harness = Harness::new_with_retry_delay(
        Vec::new(),
        0,
        Duration::from_secs(60),
        Duration::from_secs(60),
    )
    .await;
    let created = harness.create().await;
    let now = start_time(&created);
    harness.drive_active(&created.id, now).await;
    let agent = ready_agent(&created, now);
    harness.store.create_agent(agent.clone()).await.unwrap();
    let queue_at = now + Duration::from_secs(1);
    admit_revive_fixture(&harness, &created.id, queue_at).await;

    let inputs = Arc::new(Mutex::new(Vec::new()));
    let entered = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let input = ConversationInputSender::spawn(4, {
        let inputs = inputs.clone();
        let entered = entered.clone();
        let release = release.clone();
        move |input| {
            let inputs = inputs.clone();
            let entered = entered.clone();
            let release = release.clone();
            async move {
                inputs.lock().unwrap().push(input);
                entered.notify_one();
                release.notified().await;
                Ok(())
            }
        }
    });
    let (_updates, receiver) = tokio::sync::mpsc::channel(4);
    let attachment = harness
        .registry
        .attach(
            agent.id.clone(),
            agent.conversation.conversation_id.clone().unwrap(),
            agent.conversation.runtime_generation.unwrap(),
            agent.work.next_fence,
            layer2_core::RuntimeCapabilities::new([RuntimeCapability::Conversation]),
            input,
            receiver,
            DurableAgentUpdateRecorder::new(harness.store.clone()),
        )
        .unwrap();
    harness.registry.publish_and_activate(&attachment).unwrap();
    let operations = AgentOperationService::new(harness.store.clone(), harness.registry.clone());
    let sequence = match operations
        .send_message(
            &caller("owner", [Capability::UseOwnSandboxes]),
            &agent.id,
            "fenced before restart".into(),
        )
        .await
        .unwrap()
    {
        AgentMessageOutcome::Queued { sequence, .. } => sequence,
        AgentMessageOutcome::Dispatched(_) => panic!("recovery input bypassed the queue"),
    };
    let claimed = harness
        .store
        .claim_sandbox_work(
            &created.id,
            "departing-worker",
            rfc3339_at(queue_at),
            rfc3339_at(queue_at + Duration::from_secs(60)),
        )
        .await
        .unwrap()
        .unwrap();
    let dispatch = tokio::spawn({
        let operations = operations.clone();
        let agent_id = agent.id.clone();
        async move {
            operations
                .dispatch_lifecycle_queued_message(
                    &claimed,
                    &agent_id,
                    sequence,
                    rfc3339_at(queue_at),
                )
                .await
        }
    });
    entered.notified().await;
    dispatch.abort();
    assert!(dispatch.await.unwrap_err().is_cancelled());
    release.notify_one();
    tokio::task::yield_now().await;

    let before_grace = queue_at + Duration::from_secs(QUEUED_MESSAGE_DISPATCH_GRACE_SECONDS - 100);
    harness.run(&created.id, before_grace).await;
    assert_eq!(
        harness.stored(&created.id).await.work.ready_at,
        rfc3339_at(before_grace + Duration::from_secs(60)),
    );
    let still_fenced = harness.store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(
        still_fenced.conversation.queued_messages[0].state,
        QueuedMessageState::DispatchFenced
    );

    let recovery_at = queue_at + Duration::from_secs(QUEUED_MESSAGE_DISPATCH_GRACE_SECONDS);
    harness.run(&created.id, recovery_at).await;
    let recovered = harness.store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(recovered.status, AgentStatus::Working);
    assert_eq!(
        recovered.conversation.operation.as_ref().unwrap().state,
        AgentOperationDelivery::RecoveryRequired
    );
    assert_eq!(
        recovered.conversation.queued_messages[0].state,
        QueuedMessageState::RecoveryRequired
    );
    assert_eq!(inputs.lock().unwrap().len(), 1);
}

pub(super) fn ready_agent(sandbox: &Sandbox, now: SystemTime) -> Agent {
    let stamp = rfc3339_at(now);
    Agent {
        id: AgentId::generate(),
        worktree_id: layer2_core::WorktreeId::generate(),
        workspace_id: layer2_core::WorkspaceId::generate(),
        sandbox_id: sandbox.id.clone(),
        owner: sandbox.owner.clone(),
        creation_key: "lifecycle-queue-agent".into(),
        creation_fingerprint: "f".repeat(64),
        profile: queue_agent_profile(),
        capabilities: layer2_core::RuntimeCapabilities::new([RuntimeCapability::Conversation]),
        status: AgentStatus::Ready,
        conversation: ConversationState {
            turn_timeout: None,
            preferences: Default::default(),
            managed_guidance_revision: 0,
            observations: Default::default(),
            settings: None,
            conversation_id: Some("conversation-lifecycle-queue".into()),
            runtime_generation: Some(3),
            last_seq: 0,
            first_message: None,
            active_turn: None,
            operation: None,
            queued_messages: Vec::new(),
        },
        work: AgentWorkState::settled(stamp.clone()),
        failure: None,
        title: None,
        created_at: stamp.clone(),
        updated_at: stamp.clone(),
        ready_at: Some(stamp),
        stopped_at: None,
        requested_stop_reason: None,
        stop_reason: None,
        deleted_at: None,
        origin: AgentOrigin::Manual,
        revision: 1,
    }
}

fn queue_agent_profile() -> AgentProfileSnapshot {
    AgentProfileSnapshot {
        id: AgentProfileId::generate(),
        revision: 1,
        digest: "d".repeat(64),
        content: AgentProfileContent {
            isolated_agent: false,
            model: Some("gpt-test".into()),
            thinking_effort: ThinkingEffort::High,
            permission_level: PermissionLevel::Autonomous,
            skills: Vec::new(),
            system_prompt: "Be exact.".into(),
        },
    }
}

pub(super) async fn admit_revive_fixture(harness: &Harness, id: &SandboxId, now: SystemTime) {
    let current = harness.stored(id).await;
    let mut runtime = current.runtime.clone().unwrap();
    let stamp = rfc3339_at(now);
    let mut next = current.clone();
    if next.lifecycle.home.is_none() {
        let mut home = SandboxHome::reserve(
            id,
            HomeVolumePolicy {
                mode: Default::default(),
                storage_class: "fixture-storage".into(),
                capacity_gib: 8,
                template_name: "fixture-seed".into(),
                template_generation: "fixture-generation".into(),
            },
        )
        .unwrap();
        home.bind(HomeVolumeReceipt {
            native_authority: None,
            volume_id: home.request.volume_id.clone(),
            request_sha256: home.request.computed_sha256(),
            storage_reference: "fixture-home".into(),
            storage_generation: "fixture-original".into(),
        })
        .unwrap();
        next.lifecycle.home = Some(Box::new(home));
    }
    let generation = runtime.provision_generation.unwrap_or(1);
    runtime.provision_generation = Some(generation);
    next.lifecycle.runtime_generation_high_water = generation;
    next.status = SandboxStatus::Paused;
    next.runtime = None;
    settle_fixture_sandbox_work(stamp.clone(), &mut next);
    next.lifecycle.suspended_runtime = Some(Box::new(runtime.clone()));
    let at_ms = i64::try_from(
        now.duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_millis(),
    )
    .unwrap();
    let lease = ActiveOpLease::successor(
        current.operation_lease(),
        format!("fixture-revive-{}", current.revision),
        MajorOpKind::ReviveSandbox,
        "worker-a".into(),
        at_ms,
    )
    .unwrap();
    next.begin_revive(
        SandboxReviveCause::AgentMessage,
        stamp.clone(),
        lease.clone(),
    )
    .unwrap();
    assert_eq!(next.in_flight_operation(), Some(&lease));
    assert_eq!(next.retained_runtime_binding(), Some(&runtime));
    next.validate().unwrap();
    harness
        .store
        .save_sandbox(current.revision, next)
        .await
        .unwrap();
}

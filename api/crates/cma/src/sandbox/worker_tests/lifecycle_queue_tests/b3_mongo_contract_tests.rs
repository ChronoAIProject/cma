use super::*;
use crate::sandbox::scoped_sandbox_effects::RetainedSandboxEffects;
use crate::sandbox::worker_tests::lifecycle_queue_tests::retained_provider_fixture::{
    retained_dispatch_fixture_scope, retained_fixture_scope,
};
use crate::store::{MongoSandboxCredentialStore, MongoSandboxStore};
use effect_boxes::{
    admitted_effect, boxed, cancelled_pause_publication, dispatch_placed, pause_cancellation_proof,
    pause_effect, placed, reopen_dispatch, revive_publication, revive_rollback_proof,
    revive_rollback_publication,
};
use futures_util::future::LocalBoxFuture;
use mixed_reopen_scenario::mixed_reopen;
use wake_timeout_scenario::revive_timeout_fences_before_failing_wake_command_scenario;

#[path = "b3_effect_boxes.rs"]
mod effect_boxes;
#[path = "b3_mixed_reopen.rs"]
mod mixed_reopen_scenario;
#[path = "provider_replay_tests.rs"]
mod provider_replay_tests;
#[path = "ready_settlement_tests.rs"]
mod ready_settlement_tests;
#[path = "rule_d_replay_tests.rs"]
mod rule_d_replay_tests;
#[path = "b3_wake_timeout.rs"]
mod wake_timeout_scenario;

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
    retained_worker_with_funding(
        store,
        adapter,
        holder,
        Arc::new(crate::sandbox::funding::NoopFundingAdapter),
    )
    .await
}

pub(super) async fn retained_worker_with_funding(
    store: Arc<MongoSandboxStore>,
    adapter: Arc<dyn SandboxAdapter>,
    holder: &str,
    funding: Arc<dyn crate::sandbox::funding::SandboxFundingAdapter>,
) -> Arc<SandboxWorker> {
    let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
    let registry = Arc::new(LiveAgentRegistry::default());
    SandboxWorker::new_with_funding(
        SandboxWorkerDependencies {
            store: store.clone(),
            adapter,
            credentials: harness.credentials,
            workspaces: Arc::new(WorkspaceRecorder {
                actions: harness.actions.clone(),
            }),
            registry: registry.clone(),
        },
        SandboxWorkerConfig::new(holder, "test", runtime_image(), harness.policy),
        funding,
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
    crate::store::MongoSandboxStore::verify_op7_admission_pins_retained_image_and_followup().await;
}

fn c1b_paused_update_replay() -> futures_util::future::LocalBoxFuture<'static, ()> {
    Box::pin(super::super::lifecycle_queue_conflict_tests::verify_c1b_paused_update_replay())
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn c1b_paused_update_replays_pinned_two_stage_intent() {
    c1b_paused_update_replay().await;
}

pub(in crate::sandbox::worker_tests) fn complete_c1b_retained_revive<'a>(
    store: Arc<MongoSandboxStore>,
    ctx: &'a crate::sandbox::worker::fenced_timeout::OperationContext,
    reviving: &'a Sandbox,
) -> futures_util::future::LocalBoxFuture<'a, Sandbox> {
    Box::pin(complete_retained_revive_on_boot(
        store,
        ctx,
        reviving,
        "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
    ))
}

/// Publish the original-image Revive through the production receipt, with the
/// replacement Pod reporting `boot`. Publication continues any admitted image
/// update follow-up, so the returned row is the committed successor state.
pub(in crate::sandbox::worker_tests) async fn complete_retained_revive_on_boot(
    store: Arc<MongoSandboxStore>,
    ctx: &crate::sandbox::worker::fenced_timeout::OperationContext,
    reviving: &Sandbox,
    boot: &str,
) -> Sandbox {
    use crate::sandbox::worker::fenced_timeout::Confirmed;
    use crate::sandbox::worker::lifecycle::reopen_owned::{
        ReopenAttempt, ReopenAuthority, RetainedReopenBatch,
    };
    use layer3_adapter::wire::v4::{CredentialPlan, RuntimeIdentity};
    use layer3_adapter::{RuntimeCredential, RuntimeStatus};

    let source = reviving.retained_runtime_binding().unwrap();
    let home = &reviving.retained_home_recovery().unwrap().home_identity;
    let status: RuntimeStatus = serde_json::from_value(serde_json::json!({
        "sandbox_id": reviving.id.as_str(),
        "generation": ctx.runtime_generation,
        "home_identity": home,
        "boot_id": boot,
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
    let resume = resume_retained_boxed(
        &worker,
        &store,
        ctx,
        reviving,
        &source.runtime_version,
        ctx.runtime_generation,
    );
    let (handle, observed) = retained_fixture_scope(&store, ctx, "fixture-version", resume)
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
                boot_id: boot.to_owned(),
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
    let reopen =
        dispatch_retained_reopen_boxed(&worker, &store, ctx, reviving, &handle, &observed, batch);
    let receipt = retained_dispatch_fixture_scope(&store, ctx, reopen)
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

fn resume_retained_boxed<'a>(
    worker: &'a SandboxWorker,
    store: &'a MongoSandboxStore,
    ctx: &'a crate::sandbox::worker::fenced_timeout::OperationContext,
    reviving: &'a Sandbox,
    image: &'a str,
    generation: u64,
) -> futures_util::future::LocalBoxFuture<
    'a,
    Result<
        (layer3_adapter::RuntimeHandle, layer3_adapter::RuntimeStatus),
        crate::sandbox::worker::lifecycle::support::RetainedEffectError,
    >,
> {
    Box::pin(worker.resume_retained_sandbox(store, ctx, reviving, image, generation, None))
}

fn dispatch_retained_reopen_boxed<'a>(
    worker: &'a SandboxWorker,
    store: &'a MongoSandboxStore,
    ctx: &'a crate::sandbox::worker::fenced_timeout::OperationContext,
    reviving: &'a Sandbox,
    handle: &'a layer3_adapter::RuntimeHandle,
    observed: &'a layer3_adapter::RuntimeStatus,
    batch: crate::sandbox::worker::lifecycle::reopen_owned::RetainedReopenBatch,
) -> futures_util::future::LocalBoxFuture<
    'a,
    layer3_adapter::Result<
        crate::sandbox::worker::lifecycle::native_pause_revive::RetainedReviveBatch,
    >,
> {
    Box::pin(worker.dispatch_retained_reopen(store, ctx, reviving, handle, observed, batch))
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
    Box::pin(queue_completion_conflict_preserves_concurrently_admitted_message_scenario()).await;
}

async fn queue_completion_conflict_preserves_concurrently_admitted_message_scenario() {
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
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable Mongo URI is required");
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
        predecessor_member: other,
        successor_member: "fixture-member",
    });
    let effects = retained_effects(&worker, store.clone(), adapter.clone(), custody.clone()).await;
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
    predecessor_member: &'static str,
    successor_member: &'static str,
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
        use crate::agent_manager::takeover::{ConfirmedSandboxReceiver, SandboxOperationAuthority};
        use crate::sandbox::worker::fenced_timeout::QuiescenceTarget;
        use layer3_adapter::owner_protocol::{
            SandboxOwnerAcknowledgement, SandboxTransportOwner, OWNER_PROTOCOL_VERSION,
        };
        use layer3_adapter::wire::v4::RuntimeIdentity;

        assert_eq!(scope.member_instance_id, self.successor_member);
        assert_eq!(self.previous.lease.owner_member, self.predecessor_member);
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
                lease: layer3_adapter::owner_protocol::SandboxReceiverLease::Standard,
            },
        )))
    }
}

#[derive(Default)]
pub(in crate::sandbox::worker_tests) struct RetainedRuntimeObservation {
    checking_absence: tokio::sync::Notify,
    compute_absent: tokio::sync::Notify,
    suspend_calls: std::sync::atomic::AtomicUsize,
    cancellation_boot: std::sync::Mutex<Option<String>>,
    revive_inspection: std::sync::Mutex<Option<layer3_adapter::RuntimeInspection>>,
    fenced_permit: std::sync::Mutex<Option<layer3_adapter::RuntimeTransitionPermit>>,
    absence_request: std::sync::Mutex<Option<layer3_adapter::RuntimeAdoptionRequest>>,
    active_successor: Option<u64>,
    suspended_generation: std::sync::Mutex<Option<u64>>,
    failed_reopen_slot: Option<AgentId>,
    reopen_runtime: Option<layer3_adapter::RuntimeStatus>,
    resume_reply_handle: Option<RuntimeHandle>,
    expected_resume_image: Option<String>,
    provider_version_after_observation: Option<String>,
    provider_uid_after_observation: Option<String>,
    change_stopped_observation: Option<fn(&mut layer3_adapter::RetainedStartupPolicyPredecessor)>,
    transition_preparations: AtomicUsize,
    resume_calls: AtomicUsize,
    physical_transitions: Mutex<Vec<layer3_adapter::RuntimeTransitionPermit>>,
    resumed: AtomicBool,
    stopped_inspections: AtomicUsize,
    received_credential_generation: std::sync::Mutex<Option<u64>>,
    received_credentials: std::sync::Mutex<Vec<layer3_adapter::RuntimeCredential>>,
    runtime_status_reads: AtomicUsize,
}

impl RetainedRuntimeObservation {
    pub(in crate::sandbox::worker_tests) fn observing_reopen(
        status: layer3_adapter::RuntimeStatus,
        image: String,
    ) -> Self {
        Self {
            reopen_runtime: Some(status),
            expected_resume_image: Some(image),
            ..Default::default()
        }
    }

    pub(in crate::sandbox::worker_tests) fn reopen_calls(&self) -> usize {
        self.received_credentials.lock().unwrap().len()
    }

    pub(in crate::sandbox::worker_tests) fn assert_no_runtime_work(&self) {
        assert_eq!(self.reopen_calls(), 0);
        assert_eq!(self.runtime_status_reads.load(Ordering::SeqCst), 0);
        assert_eq!(self.stopped_inspections.load(Ordering::SeqCst), 0);
        assert_eq!(self.resume_calls.load(Ordering::SeqCst), 0);
        assert!(self.physical_transitions.lock().unwrap().is_empty());
    }

    pub(in crate::sandbox::worker_tests) fn confirm_compute_absence(&self) {
        self.compute_absent.notify_one();
    }

    fn suspend_calls(&self) -> usize {
        self.suspend_calls
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    fn apply_physical_transition(
        &self,
        permit: &layer3_adapter::RuntimeTransitionPermit,
        physical_change: impl FnOnce(),
    ) -> layer3_adapter::Result<()> {
        let mut applied = self.physical_transitions.lock().unwrap();
        if let Some(original) = applied
            .iter()
            .find(|original| original.operation_id == permit.operation_id)
        {
            if original != permit {
                return Err(layer3_adapter::AdapterError::OperationIdentityConflict(
                    "fixture provider transition changed its original permit".into(),
                ));
            }
            return Ok(());
        }
        physical_change();
        applied.push(permit.clone());
        Ok(())
    }
}

#[async_trait::async_trait]
impl SandboxAdapter for RetainedRuntimeObservation {
    fn retained_startup_policy(&self) -> Option<&dyn layer3_adapter::RetainedStartupPolicyControl> {
        self.expected_resume_image
            .as_ref()
            .map(|_| self as &dyn layer3_adapter::RetainedStartupPolicyControl)
    }

    fn capabilities(&self) -> layer3_adapter::AdapterCapabilities {
        Default::default()
    }

    async fn reconnect_agent(
        &self,
        _: &RuntimeHandle,
        _: u64,
        _: &layer3_adapter::AgentOpenRequest,
        _retained_settings: layer3_adapter::RetainedAgentSettings,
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
    ) -> layer3_adapter::Result<layer3_adapter::wire::v4::RestoreAndReopenBatchResponse> {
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
        self.runtime_status_reads.fetch_add(1, Ordering::SeqCst);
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
        self.transition_preparations.fetch_add(1, Ordering::SeqCst);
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
            controller_uid: self
                .provider_uid_after_observation
                .clone()
                .unwrap_or_else(|| authority.sandbox_uid.clone()),
            resource_version: self
                .provider_version_after_observation
                .clone()
                .unwrap_or_else(|| "fixture-version".into()),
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
        self.apply_physical_transition(permit, || {
            *self.suspended_generation.lock().unwrap() = Some(request.generation);
        })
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
        assert_eq!(permit.resource_version, "fixture-version");
        self.resume_calls.fetch_add(1, Ordering::SeqCst);
        self.apply_physical_transition(permit, || {
            self.resumed.store(true, Ordering::SeqCst);
        })?;
        Ok(self
            .resume_reply_handle
            .clone()
            .unwrap_or_else(|| previous.handle.clone()))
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
        if let Some(inspection) = self.revive_inspection.lock().unwrap().clone() {
            return Ok(Some(inspection));
        }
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
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable Mongo URI is required");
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
        retained_fixture_scope(
            &store,
            &pause_context,
            "fixture-version",
            pause_worker.execute_admitted(&store, &pause_context, &pause_effects)
        )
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
    let effects = retained_effects(&worker, store.clone(), adapter.clone(), custody.clone()).await;
    assert!(matches!(
        retained_fixture_scope(
            &store,
            &context,
            "fixture-version",
            worker.execute_admitted(&store, &context, &effects)
        )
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
            .count_documents(doc! {"sandbox_id": original.id.as_str(), "kind": "credential_revoke"})
            .await
            .unwrap(),
        0
    );
    client.database(&database).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn pause_waits_for_pod_absence_and_keeps_bound_home() {
    Box::pin(pause_waits_for_pod_absence_and_keeps_bound_home_scenario()).await;
}

async fn pause_waits_for_pod_absence_and_keeps_bound_home_scenario() {
    use crate::sandbox::worker::fenced_timeout::{Outcome, PhaseBError};
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable Mongo URI is required");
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
    let mut paused = placed(
        &store,
        &operation,
        admitted_effect(&worker, &store, &operation, &effects),
    );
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
        pause_effect(&worker, &store, &operation).await,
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
    Box::pin(cancel_pause_reuses_live_runtime_and_releases_exact_hold_after_restart_scenario())
        .await;
}

async fn cancel_pause_reuses_live_runtime_and_releases_exact_hold_after_restart_scenario() {
    let observed = cancel_pause_observation().await;
    let restarted = cancel_pause_restart(observed).await;
    cancel_pause_readback(restarted).await;
}

const PAUSE_ROLLBACK_PEER: &str = "CMA_TEST_PAUSE_ROLLBACK_PEER";
const PAUSE_ROLLBACK_DATABASE: &str = "CMA_TEST_PAUSE_ROLLBACK_DATABASE";
const PAUSE_ROLLBACK_SANDBOX: &str = "CMA_TEST_PAUSE_ROLLBACK_SANDBOX";

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set and a peer CMA test executable"]
async fn mixed_version_pause_rollback() {
    use crate::sandbox::worker::fenced_timeout::Outcome;
    use layer2_core::sandbox::agent_io::{AgentCommandStore, AgentResponseStatus};

    let peer = std::fs::canonicalize(std::env::var_os(PAUSE_ROLLBACK_PEER).unwrap()).unwrap();
    assert_ne!(
        peer,
        std::env::current_exe().unwrap().canonicalize().unwrap()
    );
    let observed = cancel_pause_observation().await;
    let sandbox = &observed.active.id;
    let events_before = observed.store.sandbox_events(sandbox, 0, 20).await.unwrap();
    let successor_test = format!(
        "{}::resume_mixed_version_pause_rollback",
        module_path!().trim_start_matches("cma::"),
    );
    let mut successor = tokio::process::Command::new(peer);
    successor
        .args(["--ignored", "--exact", &successor_test, "--nocapture"])
        .env(PAUSE_ROLLBACK_DATABASE, &observed.database)
        .env(PAUSE_ROLLBACK_SANDBOX, sandbox.as_str())
        .env("CHRONO_TEST_MONGODB_URI", &observed.uri)
        .kill_on_drop(true);
    let outcome = tokio::time::timeout(Duration::from_secs(50), successor.output())
        .await
        .expect("peer must complete after the predecessor's lease expires")
        .unwrap();
    let stdout = String::from_utf8_lossy(&outcome.stdout);
    assert!(
        outcome.status.success() && stdout.contains("mixed-version successor published"),
        "peer failed: {stdout}\n{}",
        String::from_utf8_lossy(&outcome.stderr)
    );
    print!("{stdout}");

    let store = &observed.store;
    let restored = store.get_sandbox(sandbox).await.unwrap().unwrap();
    assert_eq!(restored.status, SandboxStatus::Active);
    assert_eq!(restored.runtime, observed.active.runtime);
    assert_eq!(restored.lifecycle.home, observed.active.lifecycle.home);
    let live = store.get_agent(&observed.live.id).await.unwrap().unwrap();
    assert_eq!(live.status, AgentStatus::Ready);
    assert_eq!(
        live.conversation.conversation_id,
        observed.live.conversation.conversation_id
    );
    for agent in &observed.terminal_agents {
        assert_eq!(
            store.get_agent(&agent.id).await.unwrap().as_ref(),
            Some(agent)
        );
    }
    let released = store
        .get_command(&observed.command.receipt.envelope.command_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(released.status, AgentResponseStatus::Queued);
    assert_eq!(released.receipt, observed.command.receipt);
    assert_eq!(released.queue_deadline, observed.command.queue_deadline);

    let custody = Arc::new(
        MongoSandboxStore::retained_revive_fixture_custody(&observed.client, &observed.database)
            .await,
    );
    let predecessor = retained_worker(store.clone(), observed.adapter.clone()).await;
    let effects = retained_effects(&predecessor, store.clone(), observed.adapter, custody).await;
    assert_eq!(
        admitted_effect(&predecessor, store, &observed.operation, &effects)
            .await
            .unwrap(),
        Outcome::StaleFence,
    );
    assert_eq!(store.get_sandbox(sandbox).await.unwrap(), Some(restored));
    let events = store.sandbox_events(sandbox, 0, 20).await.unwrap();
    assert_eq!(&events[..events_before.len()], events_before.as_slice());
    let terminal = events[events_before.len()..].iter().filter(|event| {
        matches!(
            event.kind,
            SandboxEventKind::StatusChanged {
                from: SandboxStatus::Pausing,
                to: SandboxStatus::Active,
            }
        )
    });
    assert_eq!(terminal.count(), 1);
    observed
        .client
        .database(&observed.database)
        .drop()
        .await
        .unwrap();
    println!("mixed-version predecessor confirmed one terminal event");
}

#[tokio::test]
#[ignore = "subprocess of mixed_version_pause_rollback"]
async fn resume_mixed_version_pause_rollback() {
    use crate::agent_manager::shard_router::DispatchRouting;
    use crate::sandbox::scoped_sandbox_effects::SandboxReceiver;
    use crate::sandbox::worker::SandboxReceiverCustody;
    use mongodb::bson;

    let database = std::env::var(PAUSE_ROLLBACK_DATABASE).unwrap();
    assert!(database.starts_with("b3_pause_cancel_"));
    let sandbox = SandboxId(std::env::var(PAUSE_ROLLBACK_SANDBOX).unwrap());
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let store = Arc::new(MongoSandboxStore::open(&client, &database).await.unwrap());
    let prior = store
        .read_admitted_sandbox_operation(&sandbox, layer2_core::sandbox_shard_id(sandbox.as_str()))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(prior.lease.phase, OpExecPhase::FencingRollback);
    let rows = client
        .database(&database)
        .collection::<Document>("sandboxes");
    let filter = doc! { "_id": sandbox.as_str() };
    let row = rows.find_one(filter.clone()).await.unwrap().unwrap();
    let permit = row.get("op_runtime_transition_permit").unwrap().clone();
    let expected: layer3_adapter::RuntimeTransitionPermit =
        bson::deserialize_from_bson(permit).unwrap();
    assert_eq!(
        expected.operation_id,
        prior
            .keys()
            .supervisor_operation_key("pause.suspend")
            .as_str()
    );
    let current = store.get_sandbox(&sandbox).await.unwrap().unwrap();
    let adapter = Arc::new(RetainedRuntimeObservation::default());
    *adapter.cancellation_boot.lock().unwrap() = current.runtime.as_ref().unwrap().boot_id.clone();

    let member = "fixture-pause-successor";
    let worker = retained_worker_for(store.clone(), adapter.clone(), member).await;
    let custody =
        Arc::new(MongoSandboxStore::retained_revive_fixture_custody(&client, &database).await);
    let effects = retained_effects(&worker, store.clone(), adapter.clone(), custody).await;
    let receiver: Arc<dyn SandboxReceiverCustody> = Arc::new(PauseSuccessorReceiver {
        store: store.clone(),
        previous: prior.clone(),
        predecessor_member: "fixture-member",
        successor_member: member,
    });
    worker
        .install_scoped_operations(store.clone(), SandboxReceiver(receiver), effects)
        .unwrap();
    let routing = DispatchRouting::fixture_for(member);
    let phases = store.sandbox_phases("pausing");
    tokio::time::timeout(Duration::from_secs(35), async {
        while phases.server_time_ms().await.unwrap() < prior.lease.lease_until_ms {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert_eq!(
            worker
                .run_due_in(SystemTime::now(), &routing)
                .await
                .unwrap(),
            1
        );
    })
    .await
    .expect("ordinary due sweep must recover rollback without a wake");
    assert_eq!(
        adapter.fenced_permit.lock().unwrap().as_ref(),
        Some(&expected)
    );
    assert_eq!(adapter.suspend_calls(), 0);
    let after = rows.find_one(filter).await.unwrap().unwrap();
    let lease = after.get_document("op_lease").unwrap();
    let fence = i64::try_from(prior.lease.op_fence + 1).unwrap();
    assert_eq!(lease.get_i64("op_fence").unwrap(), fence);
    assert_eq!(lease.get_str("owner_member").unwrap(), member);
    assert_eq!(lease.get_str("op_id").unwrap(), prior.lease.op_id);
    assert_eq!(
        lease.get_i64("deadline_at_ms").unwrap(),
        prior.lease.deadline_at_ms
    );
    let receipt = after.get_document("op_terminal_result").unwrap();
    assert_eq!(receipt.get_i64("op_fence").unwrap(), fence);
    assert_eq!(
        worker
            .run_due_in(SystemTime::now(), &routing)
            .await
            .unwrap(),
        0
    );
    println!("mixed-version successor published under fence {fence}");
}

/// The admitted Pause, its held command and R1, recorded before the restart.
struct CancelPauseObserved {
    uri: String,
    client: mongodb::Client,
    database: String,
    store: Arc<MongoSandboxStore>,
    active: Sandbox,
    operation: crate::sandbox::worker::fenced_timeout::OperationContext,
    live: Agent,
    terminal_agents: Vec<Agent>,
    command: layer2_core::sandbox::agent_io::AdmittedAgentCommand,
    commands: mongodb::Collection<mongodb::bson::Document>,
    command_filter: mongodb::bson::Document,
    held: mongodb::bson::Document,
    adapter: Arc<RetainedRuntimeObservation>,
    cause: crate::sandbox::worker::fenced_timeout::RollbackCause,
}

/// The restarted worker's replay proof after its Phase R rollback.
struct CancelPauseRestarted {
    client: mongodb::Client,
    database: String,
    store: Arc<MongoSandboxStore>,
    active: Sandbox,
    operation: crate::sandbox::worker::fenced_timeout::OperationContext,
    live: Agent,
    terminal_agents: Vec<Agent>,
    command: layer2_core::sandbox::agent_io::AdmittedAgentCommand,
    commands: mongodb::Collection<mongodb::bson::Document>,
    command_filter: mongodb::bson::Document,
    adapter: Arc<RetainedRuntimeObservation>,
    cause: crate::sandbox::worker::fenced_timeout::RollbackCause,
    command_wake: Arc<tokio::sync::Notify>,
    readback: Arc<MongoSandboxStore>,
    parked: Agent,
    rollback: crate::sandbox::worker::fenced_timeout::OperationContext,
    restarted: Arc<SandboxWorker>,
    replay_proof: crate::sandbox::worker::fenced_timeout::QuiescenceProof,
}

/// Each phase starts in its own synchronous frame, so the scenario's poll
/// frame keeps only the heap pointer while that phase runs.
fn cancel_pause_observation() -> LocalBoxFuture<'static, CancelPauseObserved> {
    Box::pin(observe_cancel_pause_before_restart())
}

fn cancel_pause_restart(
    observed: CancelPauseObserved,
) -> LocalBoxFuture<'static, CancelPauseRestarted> {
    Box::pin(verify_cancel_pause_proof_after_restart(observed))
}

fn cancel_pause_readback(state: CancelPauseRestarted) -> LocalBoxFuture<'static, ()> {
    Box::pin(read_back_cancelled_pause(state))
}

async fn observe_cancel_pause_before_restart() -> CancelPauseObserved {
    use crate::sandbox::worker::fenced_timeout::{Confirmed, RollbackCause, TimeoutPersistence};
    use mongodb::bson::{doc, Document};
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable Mongo URI is required");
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
        let mut pending = placed(
            &store,
            &operation,
            pause_effect(&worker, &store, &operation),
        );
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
    CancelPauseObserved {
        uri,
        client,
        database,
        store,
        active,
        operation,
        live,
        terminal_agents,
        command,
        commands,
        command_filter,
        held,
        adapter,
        cause,
    }
}

async fn verify_cancel_pause_proof_after_restart(
    observed: CancelPauseObserved,
) -> CancelPauseRestarted {
    use crate::sandbox::worker::fenced_timeout::Outcome;
    let CancelPauseObserved {
        uri,
        client,
        database,
        store,
        active,
        operation,
        live,
        terminal_agents,
        command,
        commands,
        command_filter,
        held,
        adapter,
        cause,
    } = observed;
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
    assert!(placed(
        &readback,
        &rollback,
        pause_cancellation_proof(&restarted, &readback, &rollback, &current)
    )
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
    *adapter.cancellation_boot.lock().unwrap() = active.runtime.as_ref().unwrap().boot_id.clone();
    let replay_proof = placed(
        &readback,
        &rollback,
        pause_cancellation_proof(&restarted, &readback, &rollback, &current),
    )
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
        placed(
            &readback,
            &rollback,
            admitted_effect(&restarted, &readback, &rollback, &effects)
        )
        .await
        .unwrap(),
        Outcome::RolledBack
    ));
    CancelPauseRestarted {
        client,
        database,
        store,
        active,
        operation,
        live,
        terminal_agents,
        command,
        commands,
        command_filter,
        adapter,
        cause,
        command_wake,
        readback,
        parked,
        rollback,
        restarted,
        replay_proof,
    }
}

async fn read_back_cancelled_pause(state: CancelPauseRestarted) {
    use crate::sandbox::worker::fenced_timeout::Confirmed;
    use layer2_core::sandbox::agent_io::{AgentCommandStore, AgentResponseStatus};
    use layer2_core::sandbox::store::AgentLogStore;
    let CancelPauseRestarted {
        client,
        database,
        store,
        active,
        operation,
        live,
        terminal_agents,
        command,
        commands,
        command_filter,
        adapter,
        cause,
        command_wake,
        readback,
        parked,
        rollback,
        restarted,
        replay_proof,
    } = state;
    let command_id = &command.receipt.envelope.command_id;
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
        cancelled_pause_publication(
            &restarted,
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
    Box::pin(revive_timeout_fences_before_failing_wake_command_scenario()).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn b3_late_batch_c_loses_to_same_fence_rollback() {
    Box::pin(b3_late_batch_c_loses_to_same_fence_rollback_scenario()).await;
}

async fn b3_late_batch_c_loses_to_same_fence_rollback_scenario() {
    let fenced = late_batch_race().await;
    late_batch_rollback(fenced).await;
}

/// The superseded late batch and its same-fence R1, before the rollback.
struct LateBatchFenced {
    client: mongodb::Client,
    database: String,
    store: Arc<MongoSandboxStore>,
    custody: MongoSandboxCredentialStore,
    peer: MongoSandboxStore,
    at: String,
    reviving: Sandbox,
    agent: Agent,
    command: layer2_core::sandbox::agent_io::AdmittedAgentCommand,
    ctx: crate::sandbox::worker::fenced_timeout::OperationContext,
    fenced: crate::sandbox::worker::fenced_timeout::OperationContext,
    provider: Arc<RetainedRuntimeObservation>,
    resume: layer3_adapter::RuntimeTransitionPermit,
    sandboxes: mongodb::Collection<mongodb::bson::Document>,
    filter: mongodb::bson::Document,
    entry: mongodb::bson::Document,
}

/// Split at the late receipt: the race and its readback return before the
/// explicit rollback proof and publication run.
fn late_batch_race() -> LocalBoxFuture<'static, LateBatchFenced> {
    Box::pin(race_late_batch_against_same_fence_r1())
}

fn late_batch_rollback(state: LateBatchFenced) -> LocalBoxFuture<'static, ()> {
    Box::pin(roll_back_after_late_batch(state))
}

async fn race_late_batch_against_same_fence_r1() -> LateBatchFenced {
    use crate::sandbox::worker::fenced_timeout::{Confirmed, RollbackCause, TimeoutPersistence};
    use layer2_core::sandbox::agent_io::AgentCommandStore;
    use layer2_core::sandbox::lifecycle::OpExecPhase;
    use layer3_adapter::wire::v4::RuntimeIdentity;
    use mongodb::bson::{doc, Bson, Document};
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable Mongo URI is required");
    let client = mongodb::Client::with_uri_str(&uri).await.unwrap();
    let database = format!("b3_late_batch_{}", uuid::Uuid::new_v4().simple());
    let store = Arc::new(MongoSandboxStore::open(&client, &database).await.unwrap());
    let custody = MongoSandboxStore::retained_revive_fixture_custody(&client, &database).await;
    let second_client = mongodb::Client::with_uri_str(&uri).await.unwrap();
    let peer = MongoSandboxStore::open(&second_client, &database)
        .await
        .unwrap();
    let at = layer2_core::now_rfc3339();
    let (reviving, lease, mut agent, command, tombstones) = store.admit_reopen_fixture(&at).await;
    agent.hydrate_operation_lease(Some(lease.clone()));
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
    let source =
        crate::sandbox::runtime_attachment::retained_runtime_request(&reviving, binding, "test")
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
    let batch =
        SandboxWorker::retained_reopen_fixture_batch(&lease, runtime, &agent, tombstones, now_ms);
    let dispatch = dispatch_placed(
        &store,
        &ctx,
        reopen_dispatch(&worker, &store, &ctx, &reviving, &handle, &observed, batch),
    );
    let release = boxed(|| {
        adapter.before_releasing_reply(
            phases.mark_fencing_rollback(&ctx, Some(RollbackCause::EffectRefused)),
        )
    });
    let (result, rollback) = tokio::time::timeout(Duration::from_secs(10), async {
        tokio::join!(dispatch, release)
    })
    .await
    .expect("the receiver must hold the successful batch until R1 commits");
    assert!(matches!(
        rollback.unwrap(),
        Confirmed::Applied(RollbackCause::EffectRefused)
    ));
    assert_eq!(
        revive_publication(result.unwrap(), &store, &ctx, now_ms, &at)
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
    LateBatchFenced {
        client,
        database,
        store,
        custody,
        peer,
        at,
        reviving,
        agent,
        command,
        ctx,
        fenced,
        provider,
        resume,
        sandboxes,
        filter,
        entry,
    }
}

async fn roll_back_after_late_batch(state: LateBatchFenced) {
    use crate::sandbox::worker::fenced_timeout::{Confirmed, RollbackCause};
    use layer2_core::sandbox::agent_io::{
        AgentCommandStore, AgentResponseStatus, CommandFailureCode,
    };
    use mongodb::bson::Bson;
    let LateBatchFenced {
        client,
        database,
        store,
        custody,
        peer,
        at,
        reviving,
        agent,
        command,
        ctx,
        fenced,
        provider,
        resume,
        sandboxes,
        filter,
        entry,
    } = state;
    let binding = reviving.retained_runtime_binding().unwrap();
    let command_id = &command.receipt.envelope.command_id;
    let current = peer.get_sandbox(&reviving.id).await.unwrap().unwrap();
    // The controller published another status version before the first
    // rollback suspend could be applied. A takeover must observe it again.
    let stale = layer3_adapter::RuntimeTransitionPermit {
        operation_id: fenced
            .keys()
            .supervisor_operation_key("revive.rollback_suspend")
            .to_string(),
        action: layer3_adapter::RuntimeTransitionAction::Suspend,
        generation: fenced.runtime_generation,
        resource_version: "previous-status".into(),
        ..resume.clone()
    };
    assert_eq!(
        store
            .retained_revive_rollback_permit(&fenced, &current, Some(&stale))
            .await
            .unwrap(),
        Confirmed::Applied(Some(stale))
    );
    let rollback_worker = retained_worker(store.clone(), provider.clone()).await;
    let mut prove = placed(
        &store,
        &fenced,
        revive_rollback_proof(&rollback_worker, &store, &fenced, &current),
    );
    let receipt = tokio::time::timeout(Duration::from_secs(4), async {
        tokio::select! {
            () = provider.checking_absence.notified() => {}
            _ = &mut prove => panic!("rollback returned ahead of successor Pod absence"),
        }
        assert_eq!(*provider.fenced_permit.lock().unwrap(), Some(resume));
        assert_eq!(
            provider.physical_transitions.lock().unwrap()[0].resource_version,
            "fixture-version"
        );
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
        revive_rollback_publication(
            receipt,
            &store,
            &custody,
            &fenced,
            RollbackCause::EffectRefused,
            &at,
        )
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
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable Mongo URI is required");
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
            retained_dispatch_fixture_scope(
                &store,
                &ctx,
                worker.dispatch_retained_reopen(&store, &ctx, &reviving, &handle, &observed, batch)
            ),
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
    Box::pin(one_bad_conversation_two_ready_same_history_scenario()).await;
}

async fn one_bad_conversation_two_ready_same_history_scenario() {
    mixed_reopen(0).await;
    mixed_reopen(1).await;
}

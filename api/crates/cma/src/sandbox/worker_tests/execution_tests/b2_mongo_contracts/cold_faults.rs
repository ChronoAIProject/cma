use super::*;
use crate::sandbox::credential::tests::RoutedCredentialProvider;
use crate::sandbox::worker::fenced_timeout::{FencedTimeoutGuard, Outcome};
use layer3_adapter::hosted::{HostedBackend, InMemoryHostedBackend};
use layer3_adapter::provider::ProviderSandboxRequest;
use layer3_adapter::wire::{RequestFrame, ResponseFrame};
use layer3_adapter::{
    AdapterError, HomeVolumeAttachment, HomeVolumeReceipt, HomeVolumeRequest, HomeVolumeScope,
    HomeVolumeStore, RuntimeStartupFailure, RuntimeStartupFailureClass,
};
use std::sync::Mutex;

#[derive(Clone, Default)]
struct StartupCrashes {
    backend: InMemoryHostedBackend,
    allocations: Arc<Mutex<Vec<ProviderSandboxRequest>>>,
}

struct LostHome {
    allocation: HomeVolumeAttachment,
    sent: Mutex<bool>,
}

#[async_trait::async_trait]
impl HomeVolumeStore for LostHome {
    fn allocation_scope(&self) -> Option<HomeVolumeScope> {
        self.allocation.request.scope.clone()
    }

    async fn inventory(&self) -> layer3_adapter::Result<Vec<HomeVolumeAttachment>> {
        Ok(if *self.sent.lock().unwrap() {
            vec![self.allocation.clone()]
        } else {
            Vec::new()
        })
    }

    async fn prepare(
        &self,
        request: &HomeVolumeRequest,
    ) -> layer3_adapter::Result<HomeVolumeReceipt> {
        assert_eq!(request, &self.allocation.request);
        let mut sent = self.sent.lock().unwrap();
        assert!(!*sent, "storage preparation should be dispatched once");
        *sent = true;
        Err(AdapterError::Unavailable(
            "fixture lost the storage reply".into(),
        ))
    }

    async fn verify(&self, _: &HomeVolumeAttachment) -> layer3_adapter::Result<()> {
        panic!("the original receipt has not reached the worker");
    }

    async fn remove(
        &self,
        _: &HomeVolumeRequest,
        _: Option<&HomeVolumeReceipt>,
    ) -> layer3_adapter::Result<()> {
        panic!("the outbox owns physical cleanup");
    }
}

pub(super) async fn cold_home_reply_loss_recovers_the_original_scoped_allocation() {
    let (store, database) = create_store().await;
    let custody = Arc::new(store.create_credential_custody_fixture().await);
    let credentials = RoutedCredentialProvider::new(custody.clone()).await;
    let harness = Harness::new(Vec::new(), 0, Duration::ZERO).await;
    let sandboxes = database.collection::<Document>("sandboxes");
    for scoped in [false, true] {
        let mut sandbox = harness.create().await;
        let at = sandbox.created_at.clone();
        let binding = bootstrap::stage_binding(&database, &*custody, &mut sandbox, &at).await;
        let ctx = bootstrap::admit_with_binding(&store, sandbox, &at, Some(&binding)).await;
        store
            .core()
            .begin_cold_create_allocation(&ctx)
            .await
            .unwrap();
        let mut parent = store.read_executing_create(&ctx).await.unwrap().unwrap();
        let mut home = fixture_home(&ctx.sandbox_id);
        let original = home.attachment().unwrap();
        home.receipt = None;
        if !scoped {
            home.request.scope = None;
        }
        parent.lifecycle.home = Some(Box::new(home));
        let revision = parent.revision;
        parent.revision += 1;
        assert_eq!(
            store
                .core()
                .save_cold_create_progress(
                    &ctx,
                    revision,
                    &parent,
                    crate::store::sandbox_replacement_fields
                )
                .await
                .unwrap(),
            cma_core_store::guarded::TransitionOutcome::Applied,
        );
        let storage = Arc::new(LostHome {
            allocation: original.clone(),
            sent: Mutex::new(false),
        });
        let worker = harness.worker_with_adapter(
            "allocator",
            Arc::new(
                CodexAdapter::with_backend(harness.backend.clone(), CodexSandboxSpec::default())
                    .with_home_volumes(storage.clone()),
            ),
        );
        let execute = worker.execute_cold_create_in_fixture_scope(
            &store,
            Some(credentials.controller.as_ref()),
            &custody,
            &ctx,
        );
        let error = match execute.await {
            Ok(_) => panic!("no storage receipt was available"),
            Err(error) => error,
        };
        assert!(match error {
            PhaseBError::RetryAfter(_) => scoped,
            PhaseBError::Fatal => !scoped,
            PhaseBError::CustodyLost
            | PhaseBError::CreateCredentialExpiry
            | PhaseBError::RetainedRuntimeUnverified => false,
            PhaseBError::RetryNativeHomeAt { .. } => false,
        });
        let row = sandboxes
            .find_one(doc! {"_id": ctx.sandbox_id.as_str()})
            .await
            .unwrap()
            .unwrap();
        assert_eq!(row.contains_key("op_create_home_dispatch"), scoped);
        assert!(!row.get_bool("owner_slot_released").unwrap_or(false));
        assert_eq!(
            storage.inventory().await.unwrap().len(),
            usize::from(scoped)
        );
        assert!(harness.backend.inventory().await.unwrap().is_empty());
        if scoped {
            let phases = store.sandbox_phases("provisioning");
            let now_ms = || mongodb::bson::DateTime::now().timestamp_millis();
            let replacement = harness.worker_with_adapter(
                "replacement",
                Arc::new(
                    CodexAdapter::with_backend(
                        harness.backend.clone(),
                        CodexSandboxSpec::default(),
                    )
                    .with_home_volumes(storage),
                ),
            );
            let changed = harness.worker_with_adapter(
                "changed-provider",
                Arc::new(CodexAdapter::with_backend(
                    harness.backend.clone(),
                    CodexSandboxSpec::default(),
                )),
            );
            assert_eq!(
                FencedTimeoutGuard::new(&phases, &now_ms)
                    .run(
                        &ctx,
                        async {
                            changed
                                .execute_cold_create_in_fixture_scope(
                                    &store,
                                    Some(credentials.controller.as_ref()),
                                    &custody,
                                    &ctx,
                                )
                                .await
                                .map(|_| ())
                        },
                        async |fenced| {
                            let proof = super::allocation_proof(fenced, 0).unwrap();
                            assert!(changed
                                .capture_create_rollback(&store, fenced, proof)
                                .await
                                .is_err());
                            let proof = super::allocation_proof(fenced, 0).unwrap();
                            let (proof, receipt) = replacement
                                .capture_create_rollback(&store, fenced, proof)
                                .await?
                                .expect("original storage recovers the lost receipt");
                            assert!(matches!(&receipt.observed_home,
                                Some(crate::sandbox::worker::native_create::RollbackHome::Observed(home))
                                    if **home == original.receipt));
                            Ok(Some((proof, (fenced.clone(), receipt))))
                        },
                        async |()| panic!("a changed provider cannot publish Active"),
                        async |(proof, (fenced, receipt)), cause| {
                            store
                                .commit_create_rollback(&fenced, proof, cause, receipt, &at)
                                .await
                        },
                    )
                    .await
                    .unwrap(),
                Outcome::RolledBack,
            );
        }
        sandboxes
            .delete_one(doc! {"_id": ctx.sandbox_id.as_str()})
            .await
            .unwrap();
        database
            .collection::<Document>("provider_bindings")
            .delete_one(doc! {"_id": binding.binding_id})
            .await
            .unwrap();
    }
    assert!(credentials.mint_requests().is_empty());
    database.drop().await.unwrap();
}

#[async_trait::async_trait]
impl HostedBackend for StartupCrashes {
    async fn provision(
        &self,
        request: ProviderSandboxRequest,
    ) -> layer3_adapter::Result<RuntimeHandle> {
        self.backend.provision(request.clone()).await?;
        let mut allocations = self.allocations.lock().unwrap();
        allocations.push(request);
        let starts = allocations.len().try_into().unwrap();
        if starts < RuntimeStartupFailure::START_LIMIT {
            return Err(AdapterError::Unavailable(
                "native pool member is not ready".into(),
            ));
        }
        Err(AdapterError::RuntimeStartupHold(
            RuntimeStartupFailure::new(RuntimeStartupFailureClass::ExitedBeforeServing, starts),
        ))
    }

    async fn inventory(&self) -> layer3_adapter::Result<Vec<layer3_adapter::RuntimeObservation>> {
        self.backend.inventory().await
    }

    async fn exchange(
        &self,
        _: &RuntimeHandle,
        _: RequestFrame,
    ) -> layer3_adapter::Result<ResponseFrame> {
        panic!("a failed runtime cannot receive Bootstrap");
    }

    async fn teardown(&self, handle: &RuntimeHandle) -> layer3_adapter::Result<()> {
        self.backend.teardown(handle).await
    }
}

pub(super) async fn third_crash_releases_owner_slot_with_both_debts() {
    let (store, database) = create_store().await;
    let custody = Arc::new(store.create_credential_custody_fixture().await);
    let credentials = RoutedCredentialProvider::new(custody.clone()).await;
    let harness = Harness::new(Vec::new(), 0, Duration::ZERO).await;
    let sandbox = harness.create().await;
    let at = layer2_core::now_rfc3339();
    let mut context = admit(&store, sandbox, &at).await;
    let id = context.sandbox_id.clone();
    store
        .core()
        .begin_cold_create_allocation(&context)
        .await
        .unwrap();
    let mut parent = store
        .read_executing_create(&context)
        .await
        .unwrap()
        .unwrap();
    let home = fixture_home(&id);
    let attachment = home.attachment().unwrap();
    parent.lifecycle.home = Some(Box::new(home));
    let revision = parent.revision;
    parent.revision += 1;
    assert_eq!(
        store
            .core()
            .save_cold_create_progress(
                &context,
                revision,
                &parent,
                crate::store::sandbox_replacement_fields
            )
            .await
            .unwrap(),
        cma_core_store::guarded::TransitionOutcome::Applied,
    );

    // A predecessor can have minted before the runtime was bound. Recovery
    // must still revoke that credential when every startup attempt fails.
    credentials
        .controller
        .issue_for_create(&custody, &parent, &context, std::time::SystemTime::now())
        .await
        .unwrap();
    let backend = StartupCrashes::default();
    let image = format!("registry.example/runtime@sha256:{}", "a".repeat(64));
    let worker = |member: &str| {
        harness.worker_with_runtime_image(
            member,
            Arc::new(
                CodexAdapter::with_backend(backend.clone(), CodexSandboxSpec::default())
                    .with_home_volumes(Arc::new(InstallationHome(attachment.clone()))),
            ),
            &image,
        )
    };
    let sandboxes = database.collection::<Document>("sandboxes");
    let row = || sandboxes.find_one(doc! {"_id": id.as_str()});
    let phases = store.sandbox_phases("provisioning");
    let now_ms = || mongodb::bson::DateTime::now().timestamp_millis();
    let guard = FencedTimeoutGuard::new(&phases, &now_ms);
    let debts =
        database.collection::<Document>(cma_service_migrations::atomic_lifecycle::OUTBOX_DEBTS);
    for crash in 1..=3 {
        let attempt_worker = worker(&context.lease.owner_member);
        let outcome = guard
            .run(
                &context,
                attempt_worker.execute_cold_create_in_fixture_scope(
                    &store,
                    Some(credentials.controller.as_ref()),
                    &custody,
                    &context,
                ),
                async |fenced| {
                    assert_eq!(crash, 3);
                    let inventory = backend.inventory().await.unwrap();
                    assert_eq!(inventory.len(), 1);
                    assert!(super::allocation_proof(fenced, inventory.len()).is_none());
                    Ok(None::<crate::sandbox::worker::fenced_timeout::QuiescenceProof>)
                },
                async |_| panic!("a startup crash cannot publish Active"),
                async |_, _| panic!("compute still exists"),
            )
            .await
            .unwrap();
        assert_eq!(
            outcome,
            if crash < 3 {
                Outcome::RetryScheduled
            } else {
                Outcome::AwaitingQuiescence
            }
        );
        let current = row().await.unwrap().unwrap();
        assert_eq!(current.get_str("status").unwrap(), "provisioning");
        assert!(!current.get_bool("owner_slot_released").unwrap_or(false));
        assert_eq!(
            debts
                .count_documents(doc! {"sandbox_id": id.as_str(), "status": "pending"})
                .await
                .unwrap(),
            0,
        );
        if crash < 3 {
            assert_eq!(current.get_i64("op_attempt").unwrap(), crash);
            let retry_at = current.get_i64("op_retry_at_ms").unwrap();
            // The admitted read evaluates retry_at against MongoDB's clock.
            let delay = retry_at
                .saturating_sub(phases.server_time_ms().await.unwrap())
                .max(0);
            tokio::time::sleep(Duration::from_millis(delay as u64)).await;
            let shard = layer2_core::sandbox_shard_id(id.as_str());
            context = store
                .read_admitted_sandbox_operation(&id, shard)
                .await
                .unwrap()
                .unwrap();
            if crash == 2 {
                // Expire only the lease in the fixture. The store must perform
                // the real takeover and preserve operation identity and attempt.
                sandboxes
                    .update_one(
                        doc! {"_id": id.as_str()},
                        doc! {"$set": {
                            "op_lease.lease_until_ms": now_ms() - 1,
                        }},
                    )
                    .await
                    .unwrap();
                let previous = store
                    .read_admitted_sandbox_operation(&id, shard)
                    .await
                    .unwrap()
                    .unwrap();
                let Confirmed::Applied(successor) = phases
                    .claim_expired_operation(&previous, "replacement", previous.owner_epoch + 1)
                    .await
                    .unwrap()
                else {
                    panic!("replacement failed to claim the expired operation")
                };
                assert_eq!(successor.lease.op_id, previous.lease.op_id);
                assert!(successor.lease.op_fence > previous.lease.op_fence);
                assert_eq!(successor.attempt, previous.attempt);
                context = successor;
            }
        }
    }
    {
        let requests = backend.allocations.lock().unwrap();
        assert_eq!(requests.len(), 3);
        assert!(requests.windows(2).all(|pair| pair[0] == pair[1]));
    }
    assert_eq!(credentials.mint_requests().len(), 1);
    for observation in backend.inventory().await.unwrap() {
        backend.teardown(&observation.handle).await.unwrap();
    }
    let context = store
        .read_admitted_sandbox_operation(&id, layer2_core::sandbox_shard_id(id.as_str()))
        .await
        .unwrap()
        .unwrap();
    let replacement = worker(&context.lease.owner_member);
    assert_eq!(
        guard
            .run(
                &context,
                async { panic!("rollback cannot provision another runtime") },
                async |fenced| {
                    let remaining = backend.inventory().await.unwrap();
                    let proof = super::allocation_proof(fenced, remaining.len()).unwrap();
                    Ok(replacement
                        .capture_create_rollback(&store, fenced, proof)
                        .await?
                        .map(|(proof, receipt)| (proof, (fenced.clone(), receipt))))
                },
                async |()| panic!("rollback cannot publish Active"),
                async |(proof, (fenced, receipt)), cause| {
                    store
                        .commit_create_rollback(&fenced, proof, cause, receipt, &at)
                        .await
                },
            )
            .await
            .unwrap(),
        Outcome::RolledBack,
    );
    let failed = row().await.unwrap().unwrap();
    assert_eq!(failed.get_str("status").unwrap(), "failed");
    assert!(failed.get_bool("owner_slot_released").unwrap());
    assert_eq!(
        failed
            .get_document("owner_slot_release_origin")
            .unwrap()
            .get_i64("op_fence")
            .unwrap(),
        1
    );
    for kind in ["credential_revoke", "home_storage_release"] {
        assert_eq!(
            debts
                .count_documents(doc! {
                    "sandbox_id": id.as_str(), "kind": kind, "status": "pending",
                })
                .await
                .unwrap(),
            1
        );
    }
    database.drop().await.unwrap();
}

pub(in crate::sandbox::worker_tests::execution_tests) struct InstallationHome(
    pub(in crate::sandbox::worker_tests::execution_tests) layer3_adapter::HomeVolumeAttachment,
);

#[async_trait::async_trait]
impl layer3_adapter::HomeVolumeStore for InstallationHome {
    fn allocation_scope(&self) -> Option<layer3_adapter::HomeVolumeScope> {
        self.0.request.scope.clone()
    }

    async fn inventory(&self) -> layer3_adapter::Result<Vec<layer3_adapter::HomeVolumeAttachment>> {
        Ok(vec![self.0.clone()])
    }

    async fn prepare(
        &self,
        _: &layer3_adapter::HomeVolumeRequest,
    ) -> layer3_adapter::Result<layer3_adapter::HomeVolumeReceipt> {
        panic!("create must reuse its original home");
    }

    async fn verify(
        &self,
        home: &layer3_adapter::HomeVolumeAttachment,
    ) -> layer3_adapter::Result<()> {
        assert_eq!(home, &self.0);
        Ok(())
    }

    async fn remove(
        &self,
        _: &layer3_adapter::HomeVolumeRequest,
        _: Option<&layer3_adapter::HomeVolumeReceipt>,
    ) -> layer3_adapter::Result<()> {
        panic!("outbox settlement owns physical home deletion");
    }
}

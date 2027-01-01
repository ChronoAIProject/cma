use super::*;

fn replica(harness: &Harness) -> Arc<dyn SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes>> {
    let mut spec = CodexSandboxSpec::default();
    spec.deployment.image.uri = "registry.example/runtime:next".into();
    Arc::new(CodexAdapter::with_backend(harness.backend.clone(), spec))
}

async fn bind_fixture_runtime(harness: &Harness) -> (Sandbox, RuntimeHandle) {
    let mut sandbox = harness.create().await;
    let spec = crate::sandbox::runtime_mapping::sandbox_spec(&sandbox, "test").unwrap();
    let generation = 1;
    let request = layer3_adapter::RuntimeProvisionRequest::new(generation, spec);
    let handle = harness.adapter.provision_runtime(&request).await.unwrap();
    sandbox.runtime = Some(layer2_core::sandbox::RuntimeBinding {
        runtime_id: handle.0.clone(),
        runtime_version: runtime_image(),
        provision_generation: Some(generation),
        boot_id: None,
        bound_at: sandbox.created_at.clone(),
    });
    sandbox.lifecycle.runtime_generation_high_water = generation;
    (sandbox, handle)
}

#[tokio::test]
async fn another_replica_attaches_the_exact_binding_without_inventory_reconciliation() {
    use crate::sandbox::runtime_attachment::inspect_bound_runtime;

    let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
    let adapter = replica(&harness);
    assert!(adapter.runtime_inventory().await.unwrap().is_empty());
    let (sandbox, handle) = bind_fixture_runtime(&harness).await;
    let result = inspect_bound_runtime(adapter.as_ref(), &sandbox, "test")
        .await
        .unwrap();
    assert_eq!(result.0, handle);
    assert_eq!(sandbox.runtime.as_ref().unwrap().runtime_id, handle.0);
    assert_eq!(adapter.runtime_inventory().await.unwrap().len(), 1);
}

#[tokio::test]
async fn a_missing_bound_runtime_does_not_allocate_or_publish_failure() {
    use crate::sandbox::runtime_attachment::inspect_bound_runtime;

    let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
    let (sandbox, handle) = bind_fixture_runtime(&harness).await;
    harness.adapter.teardown(&handle).await.unwrap();
    let adapter = replica(&harness);
    let binding = sandbox.runtime.clone();
    assert!(matches!(
        inspect_bound_runtime(adapter.as_ref(), &sandbox, "test").await,
        Err(layer3_adapter::AdapterError::Unavailable(_)),
    ));
    assert!(adapter.runtime_inventory().await.unwrap().is_empty());
    assert_eq!(sandbox.runtime, binding);
    assert_eq!(sandbox.status, SandboxStatus::Provisioning);
    assert!(sandbox.failure.is_none());
}

#[test]
fn needs_fresh_open_inspection_matches_cold_or_mismatched_runtime_errors_only() {
    use crate::sandbox::runtime_attachment::needs_fresh_open_inspection;
    use layer3_adapter::AdapterError;

    assert!(needs_fresh_open_inspection::<()>(&Err(
        AdapterError::AccessRevoked
    )));
    assert!(needs_fresh_open_inspection::<()>(&Err(
        AdapterError::Unavailable("unknown runtime agent-sandbox:abc".into())
    )));
    assert!(needs_fresh_open_inspection::<()>(&Err(
        AdapterError::Rejected("runtime_mutation_identity: mismatch".into())
    )));
    assert!(!needs_fresh_open_inspection(&Ok(())));
    assert!(!needs_fresh_open_inspection::<()>(&Err(
        AdapterError::Unavailable("receiver timed out".into())
    )));
    assert!(!needs_fresh_open_inspection::<()>(&Err(
        AdapterError::Rejected("open refused".into())
    )));
}

#[tokio::test]
async fn legacy_binding_without_generation_uses_named_get_without_sandbox_list() {
    use crate::sandbox::runtime_attachment::inspect_bound_runtime;
    use layer3_adapter::{
        hosted::HostedBackend, provider::ProviderSandboxRequest, wire::ResponseFrame, AdapterError,
        RuntimeObservation,
    };

    struct NoListBackend {
        inner: InMemoryHostedBackend,
        observe_calls: AtomicUsize,
        unsupported_observe: AtomicBool,
    }

    #[async_trait::async_trait]
    impl HostedBackend for NoListBackend {
        async fn provision(
            &self,
            request: ProviderSandboxRequest,
        ) -> layer3_adapter::Result<RuntimeHandle> {
            self.inner.provision(request).await
        }

        async fn inventory(&self) -> layer3_adapter::Result<Vec<RuntimeObservation>> {
            panic!("forbidden Sandbox fleet LIST for legacy bound runtime lookup")
        }

        async fn observe_runtime(
            &self,
            handle: &RuntimeHandle,
        ) -> layer3_adapter::Result<Option<RuntimeObservation>> {
            self.observe_calls.fetch_add(1, Ordering::SeqCst);
            if self.unsupported_observe.load(Ordering::SeqCst) {
                return Err(AdapterError::Unsupported(
                    "exact runtime observation disabled".into(),
                ));
            }
            Ok(self
                .inner
                .inventory()
                .await?
                .into_iter()
                .find(|observation| observation.handle == *handle))
        }

        async fn adopt(
            &self,
            handle: &RuntimeHandle,
            request: &ProviderSandboxRequest,
        ) -> layer3_adapter::Result<Option<RuntimeObservation>> {
            self.inner.adopt(handle, request).await
        }

        async fn exchange(
            &self,
            handle: &RuntimeHandle,
            request: RequestFrame,
        ) -> layer3_adapter::Result<ResponseFrame> {
            self.inner.exchange(handle, request).await
        }

        async fn teardown(&self, handle: &RuntimeHandle) -> layer3_adapter::Result<()> {
            self.inner.teardown(handle).await
        }
    }

    let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
    let (mut sandbox, handle) = bind_fixture_runtime(&harness).await;
    sandbox.runtime.as_mut().unwrap().provision_generation = None;

    let backend = Arc::new(NoListBackend {
        inner: harness.backend.clone(),
        observe_calls: AtomicUsize::new(0),
        unsupported_observe: AtomicBool::new(false),
    });
    let mut spec = CodexSandboxSpec::default();
    spec.deployment.image.uri = "registry.example/runtime:next".into();
    let adapter: Arc<dyn SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes>> = Arc::new(CodexAdapter::new(backend.clone(), spec));

    // Legacy binding without provision_generation resolves generation via named GET, 0 LISTs.
    let (attached, _) = inspect_bound_runtime(adapter.as_ref(), &sandbox, "test")
        .await
        .unwrap();
    assert_eq!(attached, handle);
    assert_eq!(backend.observe_calls.load(Ordering::SeqCst), 1);

    // Owner mismatch is rejected without issuing a fleet Sandbox LIST.
    let mut foreign = sandbox.clone();
    foreign.id = layer2_core::SandboxId("sbx_foreign".into());
    assert!(matches!(
        inspect_bound_runtime(adapter.as_ref(), &foreign, "test").await,
        Err(AdapterError::Rejected(_))
    ));
    assert_eq!(backend.observe_calls.load(Ordering::SeqCst), 2);

    // Native agent-sandbox handle never falls back to runtime_inventory() on Unsupported.
    backend.unsupported_observe.store(true, Ordering::SeqCst);
    let mut native = sandbox;
    native.runtime.as_mut().unwrap().runtime_id = "agent-sandbox:warm-member:member-uid".into();
    assert!(matches!(
        inspect_bound_runtime(adapter.as_ref(), &native, "test").await,
        Err(AdapterError::Unsupported(_))
    ));
    assert_eq!(backend.observe_calls.load(Ordering::SeqCst), 3);
}

pub(super) mod cold_dispatch;
pub(super) mod fenced_rollback;

mod timeout_proof_tests {
    use crate::sandbox::worker::fenced_timeout::*;
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
    use layer2_core::sandbox::store::SandboxStoreError;
    use layer2_core::SandboxId;

    #[test]
    fn pause_cancellation_requires_the_original_ready_runtime_and_closed_dispatch() {
        let mut ctx = slot_context();
        ctx.resource = OperationResource::Sandbox;
        ctx.lease.op_kind = MajorOpKind::PauseSandbox;
        ctx.quiescence_target = QuiescenceTarget::RetainedRuntime {
            runtime_id: "retained-runtime".into(),
            boot_id: "original-boot".into(),
            home_identity: "original-home".into(),
        };
        for (boot, home, closed, ready, accepted) in [
            ("original-boot", "original-home", true, true, true),
            ("successor-boot", "original-home", true, true, false),
            ("original-boot", "different-home", true, true, false),
            ("original-boot", "original-home", false, true, false),
            ("original-boot", "original-home", true, false, false),
        ] {
            let evidence = QuiescenceEvidence::RetainedRuntime {
                authority: QuiescenceAuthority {
                    action_key: ctx.quiescence_key().to_string(),
                    runtime_generation: ctx.runtime_generation,
                    owner_member: ctx.lease.owner_member.clone(),
                    owner_epoch: ctx.owner_epoch,
                },
                runtime_id: "retained-runtime".into(),
                boot_id: boot.into(),
                home_identity: home.into(),
                suspend_dispatch_closed: closed,
                original_runtime_ready: ready,
            };
            assert_eq!(QuiescenceProof::confirm(&ctx, evidence).is_some(), accepted);
        }
    }

    struct ConfirmedRollback;

    #[async_trait::async_trait]
    impl TimeoutPersistence for ConfirmedRollback {
        type Error = SandboxStoreError;

        async fn refresh_incarnation(
            &self,
            context: &OperationContext,
        ) -> Result<Option<OperationContext>, SandboxStoreError> {
            Ok(Some(context.clone()))
        }

        async fn mark_fencing_rollback(
            &self,
            _: &OperationContext,
            cause: Option<RollbackCause>,
        ) -> Result<Confirmed<RollbackCause>, SandboxStoreError> {
            assert_eq!(cause, None);
            Ok(Confirmed::Replayed(RollbackCause::Deadline))
        }

        async fn schedule_retry(
            &self,
            _: &OperationContext,
            _: i64,
        ) -> Result<Confirmed<()>, SandboxStoreError> {
            panic!("a fencing rollback cannot retry Phase B")
        }
    }

    fn slot_context() -> OperationContext {
        let mut lease = ActiveOpLease::successor(
            None,
            "stop-original".into(),
            MajorOpKind::StopAgent,
            "member-a".into(),
            0,
        )
        .unwrap();
        lease.phase = OpExecPhase::FencingRollback;
        OperationContext {
            sandbox_id: SandboxId("sbx-proof-fixture".into()),
            resource: OperationResource::Agent("agt-proof-fixture".into()),
            lease,
            owner_epoch: 2,
            runtime_generation: 9,
            attempt: 0,
            quiescence_target: QuiescenceTarget::AgentSlot {
                runtime_id: "runtime-retained".into(),
                boot_id: "boot-a".into(),
                slot: "slot-one".into(),
                authority_fence: 10,
            },
        }
    }

    fn slot_evidence(ctx: &OperationContext) -> QuiescenceEvidence {
        QuiescenceEvidence::AgentSlot {
            authority: QuiescenceAuthority {
                action_key: ctx.quiescence_key().as_str().into(),
                runtime_generation: ctx.runtime_generation,
                owner_member: ctx.lease.owner_member.clone(),
                owner_epoch: ctx.owner_epoch,
            },
            runtime_id: "runtime-retained".into(),
            boot_id: "boot-a".into(),
            slot: "slot-one".into(),
            authority_fence: 11,
            surviving_processes: 0,
        }
    }

    #[tokio::test]
    async fn old_zero_process_receipt_keeps_successor_rollback_pending() {
        let original = slot_context();
        let mut new_operation = original.clone();
        new_operation.lease = ActiveOpLease::successor(
            Some(&original.lease),
            "stop-successor".into(),
            MajorOpKind::StopAgent,
            original.lease.owner_member.clone(),
            100,
        )
        .unwrap();
        new_operation.lease.phase = OpExecPhase::FencingRollback;
        let mut new_generation = original.clone();
        new_generation.runtime_generation += 1;
        let mut new_boot = original.clone();
        if let QuiescenceTarget::AgentSlot { boot_id, .. } = &mut new_boot.quiescence_target {
            *boot_id = "boot-b".into();
        }
        let mut new_epoch = original.clone();
        new_epoch.owner_epoch += 1;
        let mut new_member = original.clone();
        new_member.lease = original.lease.take_over("member-b".into(), 5_001).unwrap();
        assert_ne!(new_member.lease.op_fence, original.lease.op_fence);
        assert_eq!(new_member.quiescence_key(), original.quiescence_key());
        let guard = FencedTimeoutGuard::new(&ConfirmedRollback, &|| 1);

        for successor in [
            new_operation,
            new_generation,
            new_boot,
            new_epoch,
            new_member,
        ] {
            let observation = slot_evidence(&original);
            let result = guard
                .run(
                    &successor,
                    async { panic!("Phase B cannot run after R1") },
                    async |ctx| Ok(QuiescenceProof::confirm(ctx, observation)),
                    async |()| panic!("Phase C cannot run after R1"),
                    async |_, _| panic!("R3 cannot consume the superseded observation"),
                )
                .await
                .unwrap();
            assert_eq!(result, Outcome::AwaitingQuiescence);
        }

        let observation = slot_evidence(&original);
        let result = guard
            .run(
                &original,
                async { panic!("Phase B cannot run after R1") },
                async |ctx| Ok(QuiescenceProof::confirm(ctx, observation)),
                async |()| panic!("Phase C cannot run after R1"),
                async |proof, cause| {
                    assert_eq!(cause, RollbackCause::Deadline);
                    assert!(matches!(
                        proof.observation(),
                        QuiescenceEvidence::AgentSlot {
                            authority_fence: 11,
                            surviving_processes: 0,
                            ..
                        }
                    ));
                    Ok(Confirmed::Applied(()))
                },
            )
            .await
            .unwrap();
        assert_eq!(result, Outcome::RolledBack);
    }
}

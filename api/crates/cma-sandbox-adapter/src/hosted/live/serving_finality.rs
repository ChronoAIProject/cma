//! Exact finality checks shared by the hosted adapter lifecycle dispatch.
use super::*;
use crate::hosted_access::retirement_home;
use crate::hosted_finality;

impl HostedAdapter {
    // formal: blocked — Validate the provider receipt and release local custody only after the exact original receipt and delete operation match. | Provider receipt future and mutex | Use the checked original identity and operation before removing the cached handle. | hosted::live::adapter::finality::tests::finality_refuses_other_receipts_and_keeps_the_actual_cached_runtime
    pub(super) async fn finalize_runtime_exact(
        &self,
        original: &crate::RuntimeProvisionReceipt,
        operation_id: &str,
    ) -> crate::Result<crate::RuntimeFinalityReceipt> {
        hosted_finality::finalize(
            operation_id,
            self.backend.finalize_runtime(original, operation_id),
            |receipt| receipt.validate().map_err(Into::into),
            |receipt| receipt.original().matches_original(original),
            |receipt| receipt.delete_operation_id(),
            async {
                self.states.lock().await.remove(original.handle());
            },
        )
        .await
    }

    // formal: blocked — Retire the original rendered runtime and Home only after verification and successful provider deletion. | Provider deletion and mutex | Preserve render, route, Home identity and provider release order; the cache stays on a refusal. | hosted::live::adapter::finality::tests::retirement_without_home_refuses_before_provider_calls
    async fn retire_exact(
        &self,
        request: &crate::RuntimeAdoptionRequest,
        receiver: Option<&crate::RetirementPod>,
    ) -> crate::Result<()> {
        let rendered = self.retained_request(request, request.generation)?;
        self.verify_adoption_home_route(request)?;
        let home = retirement_home(request.spec.home_volume.as_deref())
            .map_err(|reason| AdapterError::Rejected(reason.into()))?;
        home.validate_for(&request.spec.sandbox_id)?;
        crate::hosted_finality::retire(
            self.backend
                .retire_verified(&request.handle, &rendered, home, receiver),
            async {
                self.states.lock().await.remove(&request.handle);
            },
        )
        .await
    }

    // formal: blocked — Observe retirement for the retained Home and exact runtime. | Provider finality read | Check route, actual required Home and Home identity before the original read. | hosted::live::adapter::finality::tests::retirement_without_home_refuses_before_provider_calls
    pub(super) async fn verify_retired_exact(
        &self,
        request: &crate::RuntimeAdoptionRequest,
    ) -> crate::Result<()> {
        self.verify_adoption_home_route(request)?;
        let home = retirement_home(request.spec.home_volume.as_deref())
            .map_err(|reason| AdapterError::Rejected(reason.into()))?;
        home.validate_for(&request.spec.sandbox_id)?;
        self.backend.verify_retired(&request.handle, home).await
    }

    // formal: blocked — Tear down the requested retained runtime and release the cache after success. | Provider teardown future and mutex | Preserve the original provider refusal and remove only the same handle after success. | hosted::live::adapter::finality::tests::finality_refuses_other_receipts_and_keeps_the_actual_cached_runtime
    pub(super) async fn teardown_retained_exact(
        &self,
        handle: &RuntimeHandle,
    ) -> crate::Result<()> {
        crate::hosted_finality::retire(self.backend.teardown_retained(handle), async {
            self.states.lock().await.remove(handle);
        })
        .await
    }
}

#[async_trait::async_trait]
impl crate::RuntimeRetirement<crate::ConcreteSandboxAdapterTypes> for HostedAdapter {
    // formal: blocked — Observe the exact retirement receiver under the supplied retained authority. | Provider route and observation | Preserve route, rendered request, required Home and original owner. | hosted::live::adapter::finality::tests::retirement_without_home_refuses_before_provider_calls
    async fn probe_retirement_receiver(
        &self,
        request: &crate::RuntimeAdoptionRequest,
        owner: &crate::owner_protocol::TransportOwner,
    ) -> crate::Result<crate::RetirementReceiverProbe> {
        self.verify_adoption_home_route(request)?;
        let rendered = self.retained_request(request, request.generation)?;
        let home = retirement_home(request.spec.home_volume.as_deref())
            .map_err(|reason| AdapterError::Rejected(reason.into()))?;
        self.backend
            .probe_retirement_receiver(&request.handle, &rendered, home, owner)
            .await
    }

    // formal: blocked — Challenge the originally requested receiver with the retained Home. | Provider challenge future | Require the checked same runtime and actual Home before challenge. | hosted::live::adapter::finality::tests::retirement_without_home_refuses_before_provider_calls
    async fn challenge_retirement_receiver(
        &self,
        request: &crate::RuntimeAdoptionRequest,
        receiver: &crate::receiver_failure::RetirementReceiver,
    ) -> crate::Result<bool> {
        let rendered = self.retained_request(request, request.generation)?;
        self.verify_adoption_home_route(request)?;
        if !crate::hosted_access::retirement_target(&request.handle.0, &receiver.runtime.0) {
            return Err(AdapterError::Rejected(
                "retirement receiver belongs to another runtime".into(),
            ));
        }
        let home = retirement_home(request.spec.home_volume.as_deref())
            .map_err(|reason| AdapterError::Rejected(reason.into()))?;
        self.backend
            .challenge_retirement_receiver(&request.handle, &rendered, home, receiver)
            .await
    }

    // formal: no decision — Forward the original request and exact supplied Pod to the retirement driver.
    async fn retire_unreachable(
        &self,
        request: &crate::RuntimeAdoptionRequest,
        receiver: &crate::RetirementPod,
    ) -> crate::Result<()> {
        self.retire_exact(request, Some(receiver)).await
    }
    // formal: blocked — Suspend and confirm the exact original runtime with its retained Home. | Provider suspend and status futures | Preserve the original suspend, render and verify order. | hosted::live::adapter::finality::tests::retirement_without_home_refuses_before_provider_calls
    async fn suspend_for_retirement(
        &self,
        request: &crate::RuntimeAdoptionRequest,
    ) -> crate::Result<()> {
        self.suspend_exact(request, false).await?;
        let rendered = self.retained_request(request, request.generation)?;
        self.backend
            .verify_suspended_with_home(
                &request.handle,
                &rendered,
                request.spec.home_volume.as_deref(),
                true,
            )
            .await
    }
    // formal: no decision — Forward the original request and absent receiver to the retirement driver.
    async fn retire_suspended(&self, request: &crate::RuntimeAdoptionRequest) -> crate::Result<()> {
        self.retire_exact(request, None).await
    }
    // formal: no decision — Forward the identical retirement request to the exact readback driver.
    async fn verify_retired(&self, request: &crate::RuntimeAdoptionRequest) -> crate::Result<()> {
        self.verify_retired_exact(request).await
    }
    // formal: no decision — Delegate the originally requested idle transport release.
    async fn release_idle_transport(&self, handle: &RuntimeHandle) {
        self.backend.release_idle_transport(handle).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codex::{CodexAdapter, CodexSandboxSpec};
    use crate::provider::ProviderSandboxRequest;
    use crate::{Result, RuntimeAdoptionRequest, RuntimeFinalityReceipt, RuntimeProvisionReceipt};
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct FinalityBackend {
        handle: RuntimeHandle,
        receipt: std::sync::Mutex<RuntimeFinalityReceipt>,
        finalizations: AtomicUsize,
    }

    #[async_trait::async_trait]
    impl HostedBackend for FinalityBackend {
        async fn provision(&self, _: ProviderSandboxRequest) -> Result<RuntimeHandle> {
            Ok(self.handle.clone())
        }

        async fn finalize_runtime(
            &self,
            _: &RuntimeProvisionReceipt,
            _: &str,
        ) -> Result<RuntimeFinalityReceipt> {
            self.finalizations.fetch_add(1, Ordering::Relaxed);
            Ok(self.receipt.lock().unwrap().clone())
        }

        async fn exchange(&self, _: &RuntimeHandle, _: RequestFrame) -> Result<ResponseFrame> {
            panic!("the fixture has no runtime exchange")
        }

        async fn teardown(&self, _: &RuntimeHandle) -> Result<()> {
            panic!("the fixture accepts only the explicit finality operation")
        }
    }

    #[tokio::test]
    async fn finality_refuses_other_receipts_and_keeps_the_actual_cached_runtime() {
        use cma_runtime_wire::home_volume::HomeVolumeScope;
        use cma_sandbox_contract::provider_finality::RuntimeProviderIncarnation;

        let handle = RuntimeHandle::new("agent-sandbox:sandbox-name:sandbox-uid");
        let original = RuntimeProvisionReceipt::new(
            "original-operation".into(),
            "c".repeat(64),
            "d".repeat(64),
            handle.clone(),
            RuntimeProviderIncarnation::new(
                HomeVolumeScope::from_authority("fixture", &["sandbox-source"]).unwrap(),
                "sandbox-ns".into(),
                "sandbox-name".into(),
                "sandbox-uid".into(),
                3,
                "4".into(),
                "b".repeat(64),
            ),
            "2".into(),
        );
        let receipt = |source, operation: &str, digest| {
            RuntimeFinalityReceipt::new(
                source,
                operation.into(),
                "6".into(),
                digest,
                "7".into(),
                "8".into(),
            )
        };
        let malformed = receipt(original.clone(), "delete-operation", "invalid".into());
        let backend = Arc::new(FinalityBackend {
            handle: handle.clone(),
            receipt: std::sync::Mutex::new(malformed),
            finalizations: AtomicUsize::new(0),
        });
        let adapter = CodexAdapter::new(backend.clone(), CodexSandboxSpec::default());
        let hosted = adapter.hosted();
        let spec = SandboxSpec {
            sandbox_id: "fixture-sandbox".into(),
            ..SandboxSpec::default()
        };
        assert_eq!(hosted.provision(&spec).await.unwrap(), handle);
        assert!(hosted.states.lock().await.contains_key(&handle));
        assert!(matches!(
            hosted.finalize_runtime_exact(&original, "delete-operation").await,
            Err(AdapterError::Rejected(message))
                if message == "provider finality receipt has invalid bound identity"
        ));
        assert!(hosted.states.lock().await.contains_key(&handle));

        let mut changed = serde_json::to_value(&original).unwrap();
        changed["incarnation"]["binding_resource_version"] = serde_json::json!("5");
        let successor: RuntimeProvisionReceipt = serde_json::from_value(changed).unwrap();
        assert!(successor.validate().is_ok());
        for wrong in [
            receipt(successor, "delete-operation", "e".repeat(64)),
            receipt(original.clone(), "other-operation", "e".repeat(64)),
        ] {
            *backend.receipt.lock().unwrap() = wrong;
            assert!(matches!(
                hosted.finalize_runtime_exact(&original, "delete-operation").await,
                Err(AdapterError::Rejected(message))
                    if message == "provider returned another runtime finality receipt"
            ));
            assert!(hosted.states.lock().await.contains_key(&handle));
        }

        let exact = receipt(original.clone(), "delete-operation", "e".repeat(64));
        *backend.receipt.lock().unwrap() = exact.clone();
        assert_eq!(
            hosted
                .finalize_runtime_exact(&original, "delete-operation")
                .await
                .unwrap(),
            exact,
        );
        assert!(!hosted.states.lock().await.contains_key(&handle));
        assert_eq!(backend.finalizations.load(Ordering::Relaxed), 4);
    }

    #[tokio::test]
    async fn retirement_without_home_refuses_before_provider_calls() {
        use crate::RuntimeRetirement as _;

        let (adapter, _) = CodexAdapter::in_memory(CodexSandboxSpec::default());
        let hosted = adapter.hosted();
        let handle = RuntimeHandle::new("fixture");
        let request = RuntimeAdoptionRequest::new(1, handle, SandboxSpec::default());
        let owner = crate::owner_protocol::test_support::TestAuthority::new(2);
        let receiver = crate::receiver_failure::RetirementReceiver {
            runtime: request.handle.clone(),
            pod: crate::RetirementPod::by_uid("fixture-pod".into()),
            owner: owner.owner.clone(),
        };
        assert!(matches!(
            hosted.verify_retired_exact(&request).await,
            Err(AdapterError::Rejected(message)) if message == "retirement requires the original home"
        ));
        for cause in [
            hosted.retire_unreachable(&request, &receiver.pod).await,
            hosted.retire_suspended(&request).await,
            hosted.suspend_for_retirement(&request).await,
            hosted
                .probe_retirement_receiver(&request, &owner.owner)
                .await
                .map(|_| ()),
            hosted
                .challenge_retirement_receiver(&request, &receiver)
                .await
                .map(|_| ()),
        ] {
            assert!(matches!(
                cause,
                Err(AdapterError::Rejected(message))
                    if message == "native suspension requires an exact runtime and persistent home"
            ));
        }
    }
}

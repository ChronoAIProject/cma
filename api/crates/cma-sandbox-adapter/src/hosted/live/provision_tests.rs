use super::HostedBackend;
use crate::codex::{CodexAdapter, CodexSandboxSpec};
use crate::provider::ProviderSandboxRequest;
use crate::wire::{RequestFrame, ResponseFrame};
use crate::{AdapterError, RuntimeHandle, SandboxAdapter, SandboxSpec};

struct ReusedHandleBackend;

#[async_trait::async_trait]
impl HostedBackend for ReusedHandleBackend {
    async fn provision(&self, _request: ProviderSandboxRequest) -> crate::Result<RuntimeHandle> {
        Ok(RuntimeHandle("provider-reused-handle".into()))
    }

    async fn exchange(
        &self,
        _handle: &RuntimeHandle,
        _request: RequestFrame,
    ) -> crate::Result<ResponseFrame> {
        Err(AdapterError::Unavailable("not used by this test".into()))
    }

    async fn teardown(&self, _handle: &RuntimeHandle) -> crate::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn one_provider_handle_cannot_attach_to_two_stable_identities() {
    let adapter = CodexAdapter::with_backend(ReusedHandleBackend, CodexSandboxSpec::default());
    let first = SandboxSpec {
        sandbox_id: "sandbox-a".into(),
        ..SandboxSpec::default()
    };
    assert_eq!(
        adapter.provision(&first).await.unwrap().as_str(),
        "provider-reused-handle"
    );

    let changed = SandboxSpec {
        sandbox_id: "sandbox-b".into(),
        ..first
    };
    let error = adapter.provision(&changed).await.unwrap_err();
    assert!(matches!(error, AdapterError::Rejected(detail)
        if detail.contains("reused live runtime handle")));
}

mod runtime_transition {
    use std::sync::{Arc, Mutex};

    use crate::codex::{CodexAdapter, CodexSandboxSpec};
    use crate::hosted::live::HostedBackend;
    use crate::provider::ProviderSandboxRequest;
    use crate::wire::{RequestFrame, ResponseFrame};
    use crate::{
        AdapterError, HomeVolumeAttachment, HomeVolumePolicy, HomeVolumeReceipt, HomeVolumeRequest,
        HomeVolumeStore, Result, RuntimeAdoptionRequest, RuntimeHandle, RuntimeProvisionRequest,
        RuntimeTransitionAction, RuntimeTransitionPermit, SandboxAdapter, SandboxSpec,
    };

    struct TransitionBackend {
        expected: HomeVolumeAttachment,
        calls: Mutex<Vec<&'static str>>,
    }

    #[async_trait::async_trait]
    impl HostedBackend for TransitionBackend {
        fn verify_retained_home_route(
            &self,
            handle: &RuntimeHandle,
            home: &HomeVolumeRequest,
        ) -> Result<()> {
            assert_eq!(handle.as_str(), "fixture-runtime");
            assert_eq!(home, &self.expected.request);
            Ok(())
        }

        async fn prepare_runtime_transition(
            &self,
            handle: &RuntimeHandle,
            previous: &ProviderSandboxRequest,
            operation_id: &str,
            action: RuntimeTransitionAction,
        ) -> Result<RuntimeTransitionPermit> {
            self.calls.lock().unwrap().push("prepare");
            let identity = crate::hosted::live::deployment::provider_request_identity(previous)?;
            assert_eq!(identity.generation, 2);
            Ok(RuntimeTransitionPermit {
                runtime: handle.clone(),
                generation: identity.generation,
                controller_uid: "fixture-uid".into(),
                resource_version: "12".into(),
                operation_id: operation_id.into(),
                action,
            })
        }

        async fn suspend_with_permit(
            &self,
            handle: &RuntimeHandle,
            previous: &ProviderSandboxRequest,
            permit: &RuntimeTransitionPermit,
        ) -> Result<()> {
            self.calls.lock().unwrap().push("suspend");
            assert_eq!(handle, &permit.runtime);
            assert_eq!(
                crate::hosted::live::deployment::provider_request_identity(previous)?.generation,
                permit.generation
            );
            assert_eq!(permit.operation_id, "a".repeat(64));
            assert_eq!(permit.resource_version, "12");
            Ok(())
        }

        async fn resume_with_permit(
            &self,
            handle: &RuntimeHandle,
            previous: &ProviderSandboxRequest,
            next: &ProviderSandboxRequest,
            home: Option<&HomeVolumeAttachment>,
            permit: &RuntimeTransitionPermit,
        ) -> Result<()> {
            self.calls.lock().unwrap().push("resume");
            assert_eq!(handle, &permit.runtime);
            assert_eq!(home, Some(&self.expected));
            assert_eq!(previous.image.uri, next.image.uri);
            assert_eq!(
                crate::hosted::live::deployment::provider_request_identity(previous)?.generation,
                permit.generation
            );
            assert_eq!(
                crate::hosted::live::deployment::provider_request_identity(next)?.generation,
                3
            );
            assert_eq!(permit.operation_id, "b".repeat(64));
            assert_eq!(permit.resource_version, "12");
            Ok(())
        }

        async fn fence_runtime_transition(
            &self,
            handle: &RuntimeHandle,
            permit: &RuntimeTransitionPermit,
        ) -> Result<()> {
            self.calls.lock().unwrap().push("fence");
            assert_eq!(handle, &permit.runtime);
            assert_eq!(permit.controller_uid, "fixture-uid");
            assert_eq!(permit.resource_version, "12");
            Ok(())
        }

        async fn provision(&self, _: ProviderSandboxRequest) -> Result<RuntimeHandle> {
            panic!("transition must retain the selected runtime")
        }

        async fn exchange(&self, _: &RuntimeHandle, _: RequestFrame) -> Result<ResponseFrame> {
            panic!("transition must use the provider permit")
        }

        async fn teardown(&self, _: &RuntimeHandle) -> Result<()> {
            panic!("transition must retain the selected runtime")
        }
    }

    #[async_trait::async_trait]
    impl HomeVolumeStore for TransitionBackend {
        async fn inventory(&self) -> Result<Vec<HomeVolumeAttachment>> {
            Ok(vec![self.expected.clone()])
        }

        async fn prepare(&self, _: &HomeVolumeRequest) -> Result<HomeVolumeReceipt> {
            panic!("transition must retain the recorded home")
        }

        async fn verify(&self, home: &HomeVolumeAttachment) -> Result<()> {
            assert_eq!(home, &self.expected);
            Ok(())
        }

        async fn remove(&self, _: &HomeVolumeRequest, _: Option<&HomeVolumeReceipt>) -> Result<()> {
            panic!("transition must retain the recorded home")
        }
    }

    #[tokio::test]
    async fn v4_hosted_runtime_transitions_forward_the_original_permit() {
        let request = HomeVolumeRequest {
            scope: None,
            volume_id: "fixture-home".into(),
            sandbox_id: "fixture-sandbox".into(),
            policy: HomeVolumePolicy {
                mode: Default::default(),
                storage_class: "fixture-class".into(),
                capacity_gib: 64,
                template_name: "fixture-seed".into(),
                template_generation: "fixture-template".into(),
            },
        };
        let home = HomeVolumeAttachment {
            receipt: HomeVolumeReceipt {
                native_authority: None,
                volume_id: request.volume_id.clone(),
                request_sha256: request.computed_sha256(),
                storage_reference: "fixture-volume".into(),
                storage_generation: "fixture-generation".into(),
            },
            request,
        };
        let backend = Arc::new(TransitionBackend {
            expected: home.clone(),
            calls: Mutex::default(),
        });
        let config = CodexSandboxSpec::default();
        let image = config.deployment.image.uri.clone();
        let adapter = CodexAdapter::new(backend.clone(), config).with_home_volumes(backend.clone());
        let adapter: &dyn SandboxAdapter<crate::ConcreteSandboxAdapterTypes> = &adapter;
        let spec = SandboxSpec {
            sandbox_id: "fixture-sandbox".into(),
            home_volume: Some(Box::new(home)),
            ..SandboxSpec::default()
        };
        let retained =
            RuntimeAdoptionRequest::new(2, RuntimeHandle::new("fixture-runtime"), spec.clone())
                .with_expected_image(image);
        let next = RuntimeProvisionRequest::new(3, spec);
        let suspend = adapter
            .prepare_runtime_transition(
                &retained,
                &"a".repeat(64),
                RuntimeTransitionAction::Suspend,
            )
            .await
            .unwrap();
        let mut wrong = suspend.clone();
        wrong.generation += 1;
        assert!(matches!(
            adapter.suspend_runtime_with_permit(&retained, &wrong).await,
            Err(AdapterError::Rejected(_))
        ));
        assert_eq!(*backend.calls.lock().unwrap(), ["prepare"]);
        adapter
            .suspend_runtime_with_permit(&retained, &suspend)
            .await
            .unwrap();
        adapter
            .fence_runtime_transition(&retained, &suspend)
            .await
            .unwrap();
        let resume = adapter
            .prepare_runtime_transition(&retained, &"b".repeat(64), RuntimeTransitionAction::Resume)
            .await
            .unwrap();
        assert_eq!(
            adapter
                .resume_runtime_with_permit(&retained, &next, &resume)
                .await
                .unwrap(),
            retained.handle
        );
        assert_eq!(
            *backend.calls.lock().unwrap(),
            ["prepare", "suspend", "fence", "prepare", "resume"]
        );
    }
}

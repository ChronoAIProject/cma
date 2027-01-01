//! Shared fresh authority is local to this adoption/status call, never a drain.
use super::{
    runtime_identity::{exact_identity_predicate, identity_rejection},
    runtime_lifecycle::validate_inventory,
    HostedAdapter,
};
use crate::hosted::inspection_timing;
use crate::{AdapterError, RuntimeAdoptionRequest, RuntimeInspection};

impl HostedAdapter {
    // formal: blocked — Pass the actual provider hydration, authority and retained state into the original publication sequence. | Hosted provider and runtime state mutex | The Adapter driver calls hydration_publication_allowed on actual retained fields and changes state only through the original provider callback. | hydration_refusal_leaves_layer3_state_unpublished
    pub(super) async fn publish_runtime_hydration(
        &self,
        adoption: &RuntimeAdoptionRequest,
        home: &crate::HomeVolumeAttachment,
        request: &crate::provider::ProviderSandboxRequest,
        boot_id: Option<&str>,
        authority: &dyn crate::RetainedRuntimeAuthority,
    ) -> crate::Result<()> {
        use super::runtime_lifecycle::{adopted_home_fields, runtime_fields};
        use cma_sandbox_adapter::hosted_context;

        let handle = &adoption.handle;
        hosted_context::publish_runtime_hydration(
            handle,
            &self.runtime_publications,
            &self.states,
            &(self, handle, home, authority),
            self.backend
                .hydrate_retained_runtime(handle, request, home, boot_id),
            |hydration| {
                let identity =
                    crate::hosted::deployment::provider_request_identity(hydration.request())?;
                Ok(super::RuntimeState::from_adoption(&adoption.spec, identity))
            },
            |state| {
                (
                    runtime_fields(state),
                    adopted_home_fields::fields(state.home_volume.as_deref()),
                )
            },
            |(adapter, handle, home, authority), hydration, publish| {
                adapter
                    .backend
                    .publish_retained_runtime(handle, home, hydration, *authority, publish)
            },
            || AdapterError::Rejected("retained binding was superseded".into()),
        )
        .await
    }

    // formal: blocked — Set the ordinary admission and use the common inspection path. | InspectionAdmission and provider observation | Forward the original request with ready admission. | context_inspection_waits_before_ordinary_adoption
    pub(super) async fn inspect_exact(
        &self,
        adoption: &RuntimeAdoptionRequest,
    ) -> crate::Result<Option<RuntimeInspection>> {
        self.inspect_exact_after(adoption, &crate::InspectionAdmission::ready())
            .await
    }

    // formal: blocked — Supply the original provider reads and admission effects. | Hosted backend, admission watch and runtime state | The Adapter uses the actual Home layout and provider reply before choosing the existing inspection path. | context_inspection_waits_before_ordinary_adoption
    pub(super) async fn inspect_exact_after(
        &self,
        adoption: &RuntimeAdoptionRequest,
        admission: &crate::InspectionAdmission,
    ) -> crate::Result<Option<RuntimeInspection>> {
        let home = adoption
            .spec
            .home_volume
            .as_deref()
            .map(|home| (home, home.request.policy.mode));
        cma_sandbox_adapter::hosted_context::inspect_context(
            &(self, adoption, admission),
            home,
            |(adapter, adoption, admission), home| {
                Box::pin(adapter.observe_native_context(adoption, admission, home))
            },
            |(adapter, adoption, admission), home, (_, expected), inspection| {
                Box::pin(
                    adapter.finish_native_context(adoption, admission, home, expected, inspection),
                )
            },
            |(_, _, admission)| admission.uses_consolidated_native_fallback(),
            |(adapter, adoption, admission), (request, expected)| {
                Box::pin(async move {
                    admission.wait().await?;
                    crate::reopen_diagnostics::measure(
                        "consolidated_native_fallback",
                        adapter.inspect_native_fallback(adoption, &request, expected),
                    )
                    .await
                })
            },
            |(adapter, adoption, admission)| {
                Box::pin(async move {
                    admission.wait().await?;
                    crate::reopen_diagnostics::measure(
                        "generic_adoption",
                        adapter.adopt_exact(adoption),
                    )
                    .await
                })
            },
            |(adapter, adoption, _)| Box::pin(adapter.inspect_runtime_status(&adoption.handle)),
        )
        .await
    }

    // formal: blocked — Check the provider-owning store and prepare the original native observation. | Home validation, provider scope and native provider read | Forward the exact rendered request, admission and unmodified reply. | context_native_checks_home_and_reply_before_attach
    async fn observe_native_context(
        &self,
        adoption: &RuntimeAdoptionRequest,
        admission: &crate::InspectionAdmission,
        home: &crate::HomeVolumeAttachment,
    ) -> crate::Result<(
        (
            crate::provider::ProviderSandboxRequest,
            crate::hosted::deployment::ProviderIdentity,
        ),
        Option<RuntimeInspection>,
    )> {
        home.validate_for(&adoption.spec.sandbox_id)?;
        self.verify_adoption_home_route(adoption)?;
        let homes = self.home_volumes.as_ref().ok_or_else(|| {
            AdapterError::Unsupported("durable home storage is not configured".into())
        })?;
        if home
            .request
            .scope
            .as_ref()
            .is_none_or(|scope| !homes.accepts_scope(scope))
        {
            return Err(AdapterError::Rejected(
                "native home belongs to another authority".into(),
            ));
        }
        let request = self
            .deployment
            .render_adoption(adoption, adoption.generation)?;
        let expected = crate::hosted::deployment::provider_request_identity(&request)?;
        let inspection = inspection_timing::measure(
            &adoption.spec.sandbox_id,
            "native_observation",
            self.backend
                .inspect_native_runtime_after(&adoption.handle, &request, home, admission),
        )
        .await?;
        Ok(((request, expected), inspection))
    }

    // formal: blocked — Validate the original native observation before admission and attach. | Provider inventory, typed Wire status and adoption state | Check inventory, exact identity and status before the admission wait and state write. | context_native_checks_home_and_reply_before_attach
    async fn finish_native_context(
        &self,
        adoption: &RuntimeAdoptionRequest,
        admission: &crate::InspectionAdmission,
        home: &crate::HomeVolumeAttachment,
        expected: crate::hosted::deployment::ProviderIdentity,
        inspection: RuntimeInspection,
    ) -> crate::Result<RuntimeInspection> {
        let observed = &inspection.observation;
        if validate_inventory(std::slice::from_ref(observed)).is_err() {
            return Err(identity_rejection("inventory"));
        }
        if let Some(predicate) = exact_identity_predicate(observed, &adoption.handle, &expected) {
            return Err(identity_rejection(predicate));
        }
        let status = inspection
            .status
            .as_ref()
            .ok_or_else(|| AdapterError::Rejected("native runtime status missing".into()))?;
        status.validate_for(&crate::RuntimeStatusRequest {
            sandbox_id: expected.sandbox_id.clone(),
            generation: expected.generation,
            home_identity: home.identity()?,
        })?;
        admission.wait().await?;
        self.attach_adopted_state(adoption.handle.clone(), &adoption.spec, expected)
            .await?;
        Ok(inspection)
    }
}

impl HostedAdapter {
    // formal: blocked — Construct the original hosted refresh and tool sources. | Hosted runtime state, Home identity and tool source callbacks | Use the checked retained Home layout and pair exactly the corresponding optional sources and bindings. | context_refresh_requires_a_retained_home
    pub(super) async fn bind_context_refresh(
        &self,
        handle: &crate::RuntimeHandle,
        request: &crate::AgentOpenRequest,
        settings: &super::super::HostedAgentOpenSettings,
    ) -> crate::Result<Option<super::super::HostedContextRefresh>> {
        let state = self.known_state(handle).await?;
        use cma_sandbox_adapter::{context_policy::retained_context_tool_binding, hosted_context};

        let Some(home) = hosted_context::refresh_home(
            state
                .home_volume
                .as_deref()
                .map(|home| (home, home.request.policy.mode)),
        ) else {
            return Ok(None);
        };
        let tools = settings
            .channel_tool
            .as_ref()
            .map(|b| b.acp_server())
            .into_iter()
            .chain(settings.provider_tool.as_ref().map(|b| b.acp_server()))
            .chain(settings.access_tool.as_ref().map(|b| b.acp_server()))
            .collect();
        super::super::HostedContextRefresh::new(
            self.backend.clone(),
            handle.clone(),
            crate::RuntimeStatusRequest {
                sandbox_id: state.provision.sandbox_id,
                generation: state.provision.generation,
                home_identity: home.identity()?,
            },
            &request.options.home_directory,
            request.options.working_directory.clone(),
            tools,
        )
        .map(|context| {
            let context = match retained_context_tool_binding(
                self.access_tools.as_ref(),
                settings.access_tool.as_ref(),
            ) {
                Some((source, binding)) => context.with_access(source.clone(), binding.clone()),
                None => context,
            };
            Some(
                match retained_context_tool_binding(
                    self.provider_tools.as_ref(),
                    settings.provider_tool.as_ref(),
                ) {
                    Some((source, binding)) => {
                        context.with_provider(source.clone(), binding.clone())
                    }
                    None => context,
                },
            )
        })
    }
}

#[cfg(test)]
mod hydration_boundary {
    use crate::{
        codex::{CodexAdapter, CodexSandboxSpec},
        AdapterError, HomeVolumeAttachment, HomeVolumePolicy, HomeVolumeReceipt, HomeVolumeRequest,
        RetainedRuntimeAuthority, RuntimeAdoptionRequest, RuntimeHandle, SandboxSpec,
    };

    struct UnreachedAuthority;

    #[async_trait::async_trait]
    impl RetainedRuntimeAuthority for UnreachedAuthority {
        async fn revalidate(&self) -> crate::Result<()> {
            panic!("provider refused hydration before publication");
        }
    }

    #[tokio::test]
    async fn hydration_refusal_leaves_layer3_state_unpublished() {
        let (adapter, _) = CodexAdapter::in_memory(CodexSandboxSpec::default());
        let adapter = adapter.hosted();
        let handle = RuntimeHandle::new("runtime-fixture");
        let request = HomeVolumeRequest {
            volume_id: "home-fixture".into(),
            sandbox_id: "sandbox-fixture".into(),
            policy: HomeVolumePolicy {
                mode: Default::default(),
                storage_class: "storage".into(),
                capacity_gib: 64,
                template_name: "seed".into(),
                template_generation: "seed-generation".into(),
            },
            scope: None,
        };
        let home = HomeVolumeAttachment {
            receipt: HomeVolumeReceipt {
                native_authority: None,
                volume_id: request.volume_id.clone(),
                request_sha256: request.computed_sha256(),
                storage_reference: "home-one".into(),
                storage_generation: "original-disk".into(),
            },
            request,
        };
        let adoption = RuntimeAdoptionRequest::new(
            7,
            handle.clone(),
            SandboxSpec {
                sandbox_id: "sandbox-fixture".into(),
                home_volume: Some(Box::new(home.clone())),
                ..SandboxSpec::default()
            },
        );
        let request = adapter.deployment.render_adoption(&adoption, 7).unwrap();

        assert_eq!(
            adapter
                .publish_runtime_hydration(&adoption, &home, &request, None, &UnreachedAuthority)
                .await,
            Err(AdapterError::Unsupported(
                "retained runtime binding is unavailable".into()
            )),
        );
        assert!(!adapter.states.lock().await.contains_key(&handle));
        assert!(adapter.runtime_publications.lock().unwrap()[&handle]
            .upgrade()
            .is_none());
    }
}

#[cfg(test)]
mod inspection_boundary {
    use crate::{
        codex::{CodexAdapter, CodexSandboxSpec},
        AdapterError, InspectionAdmission, RuntimeAdoptionRequest, SandboxAdapter, SandboxSpec,
    };

    #[tokio::test]
    async fn context_inspection_waits_before_ordinary_adoption() {
        let (adapter, backend) = CodexAdapter::in_memory(CodexSandboxSpec::default());
        let spec = SandboxSpec {
            sandbox_id: "sandbox-fixture".into(),
            ..SandboxSpec::default()
        };
        let handle = adapter.provision(&spec).await.unwrap();
        let adoption = RuntimeAdoptionRequest::new(1, handle.clone(), spec);
        let count = backend.requests().await.len();
        let (release, admission) = InspectionAdmission::pending();
        let mut inspection = Box::pin(adapter.hosted().inspect_exact_after(&adoption, &admission));

        assert!(futures_util::poll!(&mut inspection).is_pending());
        assert_eq!(backend.requests().await.len(), count);
        drop(release);
        assert_eq!(
            inspection.await,
            Err(AdapterError::Rejected(
                "runtime inspection was not admitted".into()
            )),
        );

        let (release, admission) = InspectionAdmission::pending();
        let mut inspection = Box::pin(adapter.hosted().inspect_exact_after(&adoption, &admission));
        assert!(futures_util::poll!(&mut inspection).is_pending());
        release.allow();
        let inspected = inspection.await.unwrap().unwrap();
        assert_eq!(inspected.observation.handle, handle);
        assert!(inspected.status.is_none());
    }

    fn full_home() -> crate::HomeVolumeAttachment {
        let mut home = super::super::runtime_lifecycle::adopted_state_tests::home_fixture();
        home.request.policy.mode = crate::HomeVolumeMode::NativeVctFullHomeV2;
        home.receipt.request_sha256 = home.request.computed_sha256();
        home.receipt
            .native_authority
            .as_mut()
            .unwrap()
            .claim
            .request
            .home = home.request.clone();
        home
    }

    fn sandbox(home: crate::HomeVolumeAttachment) -> SandboxSpec {
        SandboxSpec {
            sandbox_id: "sandbox-fixture".into(),
            home_volume: Some(Box::new(home)),
            ..SandboxSpec::default()
        }
    }

    fn identity() -> crate::hosted::deployment::ProviderIdentity {
        crate::hosted::deployment::ProviderIdentity {
            sandbox_id: "sandbox-fixture".into(),
            generation: 7,
            image_sha256: "a".repeat(43),
            spec_fingerprint: "b".repeat(43),
            runtime_contract: "4".into(),
        }
    }

    #[tokio::test]
    async fn context_native_checks_home_and_reply_before_attach() {
        let (adapter, _) = CodexAdapter::in_memory(CodexSandboxSpec::default());
        let adapter = adapter.hosted();
        let home = full_home();
        let handle = crate::RuntimeHandle::new("runtime-fixture");
        let adoption = RuntimeAdoptionRequest::new(7, handle.clone(), sandbox(home.clone()));
        let admission = InspectionAdmission::ready();
        assert_eq!(
            adapter
                .observe_native_context(&adoption, &admission, &home)
                .await
                .unwrap_err(),
            AdapterError::Unsupported("durable home storage is not configured".into()),
        );

        let expected = identity();
        let mut inspection = crate::RuntimeInspection {
            observation: crate::RuntimeObservation {
                handle: handle.clone(),
                sandbox_id: expected.sandbox_id.clone(),
                generation: expected.generation,
                image_sha256: expected.image_sha256.clone(),
                spec_fingerprint: expected.spec_fingerprint.clone(),
                runtime_contract: expected.runtime_contract.clone(),
                lifecycle: crate::RuntimeLifecycle {
                    state: "running".into(),
                    reason: None,
                },
            },
            status: None,
        };
        assert_eq!(
            adapter
                .finish_native_context(
                    &adoption,
                    &admission,
                    &home,
                    expected.clone(),
                    inspection.clone()
                )
                .await,
            Err(AdapterError::Rejected(
                "native runtime status missing".into()
            )),
        );
        assert!(!adapter.states.lock().await.contains_key(&handle));

        inspection.status = Some(serde_json::from_value(serde_json::json!({
            "sandbox_id": "sandbox-fixture", "generation": 7, "home_identity": home.identity().unwrap(),
            "boot_id": "b".repeat(32), "installation_ready": true, "credential_ready": true,
            "restore_pending": false, "agent_processes": 0
        })).unwrap());
        let (release, pending) = InspectionAdmission::pending();
        let mut provision = Box::pin(adapter.finish_native_context(
            &adoption,
            &pending,
            &home,
            expected.clone(),
            inspection.clone(),
        ));
        assert!(futures_util::poll!(&mut provision).is_pending());
        assert!(!adapter.states.lock().await.contains_key(&handle));
        release.allow();
        assert_eq!(provision.await, Ok(inspection));
        assert_eq!(adapter.states.lock().await[&handle].provision, expected);
    }

    #[tokio::test]
    async fn context_refresh_requires_a_retained_home() {
        use crate::{AgentOpenRequest, HomeVolumeMode, RuntimeHandle, RuntimeOptions};

        let (adapter, _) = CodexAdapter::in_memory(CodexSandboxSpec::default());
        let adapter = adapter.hosted();
        let handle = RuntimeHandle::new("runtime-fixture");
        let request = AgentOpenRequest::new(
            "operation".to_owned(),
            RuntimeOptions {
                working_directory: "/home/cma/project".to_owned(),
                home_directory: "/home/cma".to_owned(),
                ..RuntimeOptions::default()
            },
            None,
        );
        let settings = adapter.runtime.open_settings(&request).unwrap();
        let base = full_home();
        for layout in [
            None,
            Some(HomeVolumeMode::NativeVctEmptyV1),
            Some(HomeVolumeMode::NativeVctFullHomeV2),
        ] {
            let mut state =
                super::super::RuntimeState::from_adoption(&sandbox(base.clone()), identity());
            state.home_volume = layout.map(|mode| {
                let mut home = base.clone();
                home.request.policy.mode = mode;
                home.receipt.request_sha256 = home.request.computed_sha256();
                home.receipt
                    .native_authority
                    .as_mut()
                    .unwrap()
                    .claim
                    .request
                    .home = home.request.clone();
                Box::new(home)
            });
            adapter.states.lock().await.insert(handle.clone(), state);
            assert_eq!(
                adapter
                    .bind_context_refresh(&handle, &request, &settings)
                    .await
                    .unwrap()
                    .is_some(),
                layout == Some(HomeVolumeMode::NativeVctFullHomeV2),
            );
        }
    }
}

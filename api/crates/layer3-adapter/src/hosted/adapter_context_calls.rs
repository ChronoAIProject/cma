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
            self.backend.hydrate_retained_runtime(handle, request, home, boot_id),
            |hydration| {
                let identity =
                    crate::hosted::deployment::provider_request_identity(hydration.request())?;
                Ok(super::RuntimeState::from_adoption(&adoption.spec, identity))
            },
            |state| (runtime_fields(state), adopted_home_fields::fields(state.home_volume.as_deref())),
            |(adapter, handle, home, authority), hydration, publish| {
                adapter.backend.publish_retained_runtime(handle, home, hydration, *authority, publish)
            },
            || AdapterError::Rejected("retained binding was superseded".into()),
        )
        .await
    }

    pub(super) async fn inspect_exact(
        &self,
        adoption: &RuntimeAdoptionRequest,
    ) -> crate::Result<Option<RuntimeInspection>> {
        self.inspect_exact_after(adoption, &crate::InspectionAdmission::ready())
            .await
    }

    pub(super) async fn inspect_exact_after(
        &self,
        adoption: &RuntimeAdoptionRequest,
        admission: &crate::InspectionAdmission,
    ) -> crate::Result<Option<RuntimeInspection>> {
        if let Some(home) = adoption
            .spec
            .home_volume
            .as_deref()
            .filter(|home| home.request.policy.is_native_vct())
        {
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
            if let Some(inspection) = inspection_timing::measure(
                &adoption.spec.sandbox_id,
                "native_observation",
                self.backend.inspect_native_runtime_after(
                    &adoption.handle,
                    &request,
                    home,
                    admission,
                ),
            )
            .await?
            {
                let observed = &inspection.observation;
                if validate_inventory(std::slice::from_ref(observed)).is_err() {
                    return Err(identity_rejection("inventory"));
                }
                if let Some(predicate) =
                    exact_identity_predicate(observed, &adoption.handle, &expected)
                {
                    return Err(identity_rejection(predicate));
                }
                let status = inspection.status.as_ref().ok_or_else(|| {
                    AdapterError::Rejected("native runtime status missing".into())
                })?;
                status.validate_for(&crate::RuntimeStatusRequest {
                    sandbox_id: expected.sandbox_id.clone(),
                    generation: expected.generation,
                    home_identity: home.identity()?,
                })?;
                admission.wait().await?;
                self.attach_adopted_state(adoption.handle.clone(), &adoption.spec, expected)
                    .await?;
                return Ok(Some(inspection));
            }
            if admission.uses_consolidated_native_fallback() {
                admission.wait().await?;
                return crate::reopen_diagnostics::measure(
                    "consolidated_native_fallback",
                    self.inspect_native_fallback(adoption, &request, expected),
                )
                .await;
            }
        }
        admission.wait().await?;
        let Some(observation) =
            crate::reopen_diagnostics::measure("generic_adoption", self.adopt_exact(adoption))
                .await?
        else {
            return Ok(None);
        };
        let status = if adoption.spec.home_volume.is_some() {
            Some(self.inspect_runtime_status(&adoption.handle).await?)
        } else {
            None
        };
        Ok(Some(RuntimeInspection {
            observation,
            status,
        }))
    }
}

impl HostedAdapter {
    pub(super) async fn bind_context_refresh(
        &self,
        handle: &crate::RuntimeHandle,
        request: &crate::AgentOpenRequest,
        settings: &super::super::HostedAgentOpenSettings,
    ) -> crate::Result<Option<super::super::HostedContextRefresh>> {
        let state = self.known_state(handle).await?;
        let Some(home) = state
            .home_volume
            .as_ref()
            .filter(|home| home.request.policy.mounts_full_home())
        else {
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
            let context = match (&self.access_tools, &settings.access_tool) {
                (Some(source), Some(binding)) => {
                    context.with_access(source.clone(), binding.clone())
                }
                _ => context,
            };
            Some(match (&self.provider_tools, &settings.provider_tool) {
                (Some(source), Some(binding)) => {
                    context.with_provider(source.clone(), binding.clone())
                }
                _ => context,
            })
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

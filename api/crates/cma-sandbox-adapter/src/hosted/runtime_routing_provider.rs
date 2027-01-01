//! Implementation bound to the original Layer 3 caller types.

#[doc(hidden)]
#[macro_export]
macro_rules! hosted_runtime_routing_provider {
    () => {
use super::*;

/// Persistence port for the provider chosen before a runtime creation request.
#[async_trait::async_trait]
pub trait RuntimeRoutingStore: Send + Sync {
    /// Inspect the currently eligible route without recording a new selection.
    async fn preview(
        &self,
        _sandbox: &str,
        _generation: u64,
        _default_new: bool,
    ) -> Result<Option<bool>> {
        Ok(None)
    }

    async fn select(&self, sandbox: &str, generation: u64, default_new: bool) -> Result<bool>;
}

impl RuntimeBackends {
    pub(super) fn retirement_backend(
        &self,
        handle: &RuntimeHandle,
        home: &HomeVolumeAttachment,
    ) -> Result<&dyn HostedBackend> {
        self.verify_retained_home_route(handle, &home.request)?;
        self.for_handle(handle)
    }

    pub(super) fn check_retained_home_route(
        &self,
        handle: &RuntimeHandle,
        home: &crate::HomeVolumeRequest,
    ) -> Result<()> {
        self.require_home_routes(home)?;
        if let Some(routes) = &self.home_routes {
            if routes.is_native(home)? != matches!(cma_sandbox_adapter::runtime_routing_backend_ingress::admitted_runtime_route(true, handle.0.as_bytes()), cma_sandbox_adapter::runtime_routing_backend_ingress::AdmittedRuntimeRoute::AgentSandbox)
                && !(home.scope.is_none() && routes.shares_legacy_authority())
            {
                return Err(AdapterError::Rejected(
                    "retained runtime conflicts with its recorded home authority".into(),
                ));
            }
        }
        self.for_handle(handle)?;
        Ok(())
    }
    pub(super) fn require_home_routes(&self, home: &crate::HomeVolumeRequest) -> Result<()> {
        if cma_sandbox_adapter::hosted_backend_policy::scoped_home_routes_missing(self.home_routes.is_some(), home.scope.is_some()) {
            return Err(AdapterError::Rejected(
                "recorded home storage authority is not configured".into(),
            ));
        }
        Ok(())
    }
    pub(super) fn select(&self, agent_sandbox: bool) -> Result<&dyn HostedBackend> {
        let backend = if agent_sandbox {
            &self.agent_sandbox
        } else {
            &self.opensandbox
        };
        backend.as_deref().ok_or_else(|| {
            AdapterError::Unavailable("recorded runtime provider is not configured".into())
        })
    }
    pub(super) async fn allocation_provider(
        &self,
        request: &ProviderSandboxRequest,
    ) -> Result<bool> {
        let identity = crate::hosted::deployment::provider_request_identity(request)?;
        self.routing
            .select(
                &identity.sandbox_id,
                identity.generation,
                self.allocate_agent_sandbox,
            )
            .await
    }
    pub(super) async fn allocation_backend(
        &self,
        request: &ProviderSandboxRequest,
    ) -> Result<&dyn HostedBackend> {
        let selected = self.allocation_provider(request).await?;
        let backend = self.select(selected)?;
        if crate::create_allocation::ALLOCATION_DISPATCH
            .try_with(|_| ())
            .is_ok()
            && !backend.supports_journaled_create(request).await?
        {
            return Err(AdapterError::Rejected(
                "recorded runtime route does not support journaled Create".into(),
            ));
        }
        Ok(backend)
    }

    pub(super) fn for_handle(&self, handle: &RuntimeHandle) -> Result<&dyn HostedBackend> {
        self.select(matches!(cma_sandbox_adapter::runtime_routing_backend_ingress::admitted_runtime_route(true, handle.0.as_bytes()), cma_sandbox_adapter::runtime_routing_backend_ingress::AdmittedRuntimeRoute::AgentSandbox))
    }
}
    };
}

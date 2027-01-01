//! Implementation bound to the original Layer 3 caller types.

#[doc(hidden)]
#[macro_export]
macro_rules! hosted_runtime_routing_provider {
    () => {
use super::*;
use cma_sandbox_adapter::runtime_route_policy::{home_route, native_runtime_handle, journaled_create_route, HomeRoute, CreateRoute};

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
            if !home_route_matches(routes, routes.is_native(home)?, native_runtime_handle(handle.0.as_bytes()), home.scope.is_some())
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
        let guarded = crate::create_allocation::ALLOCATION_DISPATCH.try_with(|_| ()).is_ok();
        if journaled_create_route(guarded, None) == CreateRoute::ObserveJournalSupport
            && journaled_create_route(guarded, Some(backend.supports_journaled_create(request).await?)) != CreateRoute::Allowed
        {
            return Err(AdapterError::Rejected(
                "recorded runtime route does not support journaled Create".into(),
            ));
        }
        Ok(backend)
    }

    pub(super) fn for_handle(&self, handle: &RuntimeHandle) -> Result<&dyn HostedBackend> {
        self.select(native_runtime_handle(handle.0.as_bytes()))
    }
}
pub(super) fn home_route_matches(
    routes: &crate::RoutedHomeVolumes, home_native: bool, runtime_native: bool, scoped: bool,
) -> bool {
    match home_route(home_native, runtime_native, scoped, None) {
        HomeRoute::Allowed => true,
        HomeRoute::Refused => false,
        HomeRoute::ObserveLegacy =>
            home_route(home_native, runtime_native, scoped, Some(routes.shares_legacy_authority())) == HomeRoute::Allowed,
    }
}
    };
}

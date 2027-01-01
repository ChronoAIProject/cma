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
    // formal: no decision — Return the original unconditional absence of a preview at the default routing store.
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
    // formal: no decision — Require the existing retained Home route then resolve the original handle provider.
    pub(super) fn retirement_backend(
        &self,
        handle: &RuntimeHandle,
        home: &HomeVolumeAttachment,
    ) -> Result<&dyn HostedBackend> {
        self.verify_retained_home_route(handle, &home.request)?;
        self.for_handle(handle)
    }

    // formal: core — Require the original Home configuration and validate the actual stored-handle route before allowing the provider lookup. | hosted::runtime_route_policy::home_route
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
    // formal: core — Refuse an absent route configuration for the actual scoped Home. | hosted::backend_policy::scoped_home_routes_missing
    pub(super) fn require_home_routes(&self, home: &crate::HomeVolumeRequest) -> Result<()> {
        if cma_sandbox_adapter::hosted_backend_policy::scoped_home_routes_missing(self.home_routes.is_some(), home.scope.is_some()) {
            return Err(AdapterError::Rejected(
                "recorded home storage authority is not configured".into(),
            ));
        }
        Ok(())
    }
    // formal: core — Return exactly the provider selected by the stored route and refuse absent configuration. | hosted::runtime_route_policy::configured_provider
    pub(super) fn select(&self, agent_sandbox: bool) -> Result<&dyn HostedBackend> {
        cma_sandbox_adapter::runtime_route_policy::configured_provider(
            agent_sandbox, self.opensandbox.as_deref(), self.agent_sandbox.as_deref(),
        ).ok_or_else(|| {
            AdapterError::Unavailable("recorded runtime provider is not configured".into())
        })
    }
    // formal: no decision — Forward the original request identity and configured default to the persistence port.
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
    // formal: core — Require existing journaled Create support only on the guarded allocation path and preserve the first port refusal. | hosted::runtime_route_policy::journaled_create_route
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

    // formal: core — Resolve the actual retained handle classification through the selected provider port. | hosted::runtime_route_policy::native_runtime_handle
    pub(super) fn for_handle(&self, handle: &RuntimeHandle) -> Result<&dyn HostedBackend> {
        self.select(native_runtime_handle(handle.0.as_bytes()))
    }
}
// formal: core — Resolve Home route admission from the exact provider classifications, scope and lazy shared-legacy observation. | hosted::runtime_route_policy::home_route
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

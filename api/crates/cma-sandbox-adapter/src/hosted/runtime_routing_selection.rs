//! Choose among runtime providers for allocations and recorded homes, and fan

#[doc(hidden)]
#[macro_export]
macro_rules! hosted_runtime_routing_selection {
    () => {
use super::*;
use super::provider::home_route_matches;
use $crate::runtime_route_policy::{batch_provider_routes, binding_headroom, funding_route, runtime_existence, provider_existence, ExistencePlan, FundingRoute};

impl RuntimeBackends {
    // formal: core — Select the complete originally used provider set and retain its minimum observed binding headroom. | hosted::runtime_route_policy::batch_provider_routes
    pub(super) fn batch_startup_binding_headroom(
        &self,
        handles: &[RuntimeHandle],
    ) -> Option<usize> {
        // Count the whole batch against every selected owner; never sum capacities.
        let handles_bytes: Vec<_> = handles.iter().map(|handle| handle.0.as_bytes()).collect();
        let (legacy, native) = batch_provider_routes(&handles_bytes);
        let mut headroom = usize::MAX;
        if legacy {
            headroom = binding_headroom(headroom, self.select(false).ok()?.startup_binding_headroom(handles)?);
        }
        if native {
            headroom = binding_headroom(headroom, self.select(true).ok()?.startup_binding_headroom(handles)?);
        }
        Some(headroom)
    }

    // formal: blocked — Reserve through the persisted allocation route when configured. | Routing store and Home provider effect | Preserve the original successful clone only when the route configuration is absent. | home_selection_persists_provider_before_allocation_and_keeps_it_on_retry
    pub(super) async fn reserve_routed_home(
        &self,
        request: &ProviderSandboxRequest,
        home: &crate::HomeVolumeRequest,
    ) -> Result<crate::HomeVolumeRequest> {
        self.require_home_routes(home)?;
        let selected = self.allocation_provider(request).await?;
        self.select(selected)?;
        match &self.home_routes {
            Some(routes) => routes.reserve_for(selected, home),
            None => Ok(home.clone()),
        }
    }

    // formal: core — Check the original selected allocation against actual Home scope and route before resolving the backend. | hosted::runtime_route_policy::home_route
    pub(super) async fn verify_allocation_home_route(
        &self,
        request: &ProviderSandboxRequest,
        home: &crate::HomeVolumeRequest,
    ) -> Result<()> {
        self.require_home_routes(home)?;
        let Some(routes) = &self.home_routes else {
            return Ok(());
        };
        let native = routes.is_native(home)?;
        let identity = crate::hosted::deployment_bridge::provider_request_identity(request)?;
        let selected = self
            .routing
            .select(&identity.sandbox_id, identity.generation, native)
            .await?;
        if !home_route_matches(routes, native, selected, home.scope.is_some()) {
            return Err(AdapterError::Rejected(
                "runtime provider conflicts with its recorded home authority".into(),
            ));
        }
        self.select(selected)?;
        Ok(())
    }

    // formal: core — Require the original Home route admission before requesting the native pool capability. | hosted::runtime_route_policy::home_route
    pub(super) fn routed_native_pools_for_home(
        &self,
        home: &crate::HomeVolumeRequest,
    ) -> Result<Option<&dyn crate::agent_sandbox::native::NativePoolControl>> {
        self.require_home_routes(home)?;
        if let Some(routes) = &self.home_routes {
            if !home_route_matches(routes, routes.is_native(home)?, true, home.scope.is_some()) {
                return Ok(None);
            }
        }
        Ok(self.native_pools())
    }

    // formal: blocked — Require the actual persisted native route before calling the canary port. | Routing store and native pool provider effect | Preserve the original refused non-native route. | durable_provider_conflict_refuses_both_runtime_dispatch_paths_before_backend_creation
    pub(super) async fn select_routed_canary_pool(
        &self,
        request: &ProviderSandboxRequest,
        image: &crate::RuntimeImage,
        home: &crate::HomeVolumeRequest,
    ) -> Result<crate::agent_sandbox::native::NativePoolBinding> {
        self.require_home_routes(home)?;
        if !self.allocation_provider(request).await? {
            return Err(AdapterError::Rejected(
                "runtime canary requires native allocation".into(),
            ));
        }
        self.select(true)?
            .select_native_canary_pool(request, image, home)
            .await
    }

    // formal: core — Select the existing handle, new allocation, or absent deadline from the original request. | hosted::runtime_route_policy::funding_route
    pub(super) async fn validate_routed_funding(
        &self,
        request: &ProviderSandboxRequest,
        existing: Option<&RuntimeHandle>,
    ) -> Result<()> {
        match funding_route(request.funded_until, existing) {
            FundingRoute::NoDeadline => Ok(()),
            FundingRoute::Existing(handle) => self.for_handle(handle)?.validate_funding(request, Some(handle)).await,
            FundingRoute::Allocate => {
                let selected = self.allocation_provider(request).await?;
                self.select(selected)?.validate_funding(request, None).await
            }
        }
    }

    // formal: core — Read only configured providers in the original native-first order and return the exact selected presence or error. | hosted::runtime_route_policy::runtime_existence
    pub(super) async fn runtime_exists_in_any_provider(&self, sandbox_id: &str) -> Result<bool> {
        let mut native = None;
        let mut legacy = None;
        loop {
            match runtime_existence(
                provider_existence(self.agent_sandbox.is_some(), native.as_ref()),
                provider_existence(self.opensandbox.is_some(), legacy.as_ref()),
            ) {
                ExistencePlan::ObserveNative => {
                    native = Some(self.select(true)?.runtime_exists_for_sandbox(sandbox_id).await);
                }
                ExistencePlan::ObserveLegacy => {
                    legacy = Some(self.select(false)?.runtime_exists_for_sandbox(sandbox_id).await);
                }
                ExistencePlan::Found => return Ok(true),
                ExistencePlan::Absent => return Ok(false),
                ExistencePlan::ReturnNativeError => return native.expect("observed native provider"),
                ExistencePlan::ReturnLegacyError => return legacy.expect("observed legacy provider"),
                ExistencePlan::Unsupported => return Err(AdapterError::Unsupported(
                    "runtime existence checks require a configured provider".into(),
                )),
            }
        }
    }

    // formal: no decision — Read all configured provider inventories in the original native-then-legacy order and append every returned record.
    pub(super) async fn inventory_all_providers(&self) -> Result<Vec<RuntimeObservation>> {
        let mut all = Vec::new();
        for backend in [&self.agent_sandbox, &self.opensandbox]
            .into_iter()
            .flatten()
        {
            all.extend(backend.inventory().await?);
        }
        Ok(all)
    }
}
    };
}

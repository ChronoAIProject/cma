//! Choose among runtime providers for allocations and recorded homes, and fan

#[doc(hidden)]
#[macro_export]
macro_rules! hosted_runtime_routing_selection {
    () => {
use super::*;

impl RuntimeBackends {
    pub(super) fn batch_startup_binding_headroom(
        &self,
        handles: &[RuntimeHandle],
    ) -> Option<usize> {
        // Count the whole batch against every selected owner; never sum capacities.
        let mut headroom = usize::MAX;
        for native in [false, true] {
            if handles
                .iter()
                .any(|handle| handle.0.starts_with("agent-sandbox:") == native)
            {
                headroom = headroom.min(
                    self.select(native)
                        .ok()?
                        .startup_binding_headroom(handles)?,
                );
            }
        }
        Some(headroom)
    }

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
        let identity = crate::hosted::deployment::provider_request_identity(request)?;
        let selected = self
            .routing
            .select(&identity.sandbox_id, identity.generation, native)
            .await?;
        if native != selected && !(home.scope.is_none() && routes.shares_legacy_authority()) {
            return Err(AdapterError::Rejected(
                "runtime provider conflicts with its recorded home authority".into(),
            ));
        }
        self.select(selected)?;
        Ok(())
    }

    pub(super) fn routed_native_pools_for_home(
        &self,
        home: &crate::HomeVolumeRequest,
    ) -> Result<Option<&dyn crate::agent_sandbox::NativePoolControl>> {
        self.require_home_routes(home)?;
        if let Some(routes) = &self.home_routes {
            if !(routes.is_native(home)?
                || home.scope.is_none() && routes.shares_legacy_authority())
            {
                return Ok(None);
            }
        }
        Ok(self.native_pools())
    }

    pub(super) async fn select_routed_canary_pool(
        &self,
        request: &ProviderSandboxRequest,
        image: &crate::RuntimeImage,
        home: &crate::HomeVolumeRequest,
    ) -> Result<crate::agent_sandbox::NativePoolBinding> {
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

    pub(super) async fn validate_routed_funding(
        &self,
        request: &ProviderSandboxRequest,
        existing: Option<&RuntimeHandle>,
    ) -> Result<()> {
        if !cma_sandbox_adapter::hosted_backend_policy::funded_deadline(request.funded_until) {
            return Ok(());
        }
        if let Some(handle) = existing {
            return self
                .for_handle(handle)?
                .validate_funding(request, Some(handle))
                .await;
        }
        let selected = self.allocation_provider(request).await?;
        self.select(selected)?.validate_funding(request, None).await
    }

    pub(super) async fn runtime_exists_in_any_provider(&self, sandbox_id: &str) -> Result<bool> {
        if self.agent_sandbox.is_none() && self.opensandbox.is_none() {
            return Err(AdapterError::Unsupported(
                "runtime existence checks require a configured provider".into(),
            ));
        }
        let mut absence = Ok(false);
        for backend in [&self.agent_sandbox, &self.opensandbox]
            .into_iter()
            .flatten()
        {
            match backend.runtime_exists_for_sandbox(sandbox_id).await {
                Ok(true) => return Ok(true),
                Ok(false) => {}
                Err(error) => absence = Err(error),
            }
        }
        absence
    }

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

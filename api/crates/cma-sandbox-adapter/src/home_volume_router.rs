//! Exact storage authority follows the persisted request, including before its
//! first PVC response. Provider defaults are consulted only during reservation.
use std::sync::Arc;

use cma_sandbox_contract::home_routing::{
    check_home_finality_acknowledgement, check_home_provider_scopes, check_original_home_scope,
    classify_home_reservation, home_acknowledgement_matches, scoped_home_is_native,
    shared_legacy_home_scope, HomeReservation,
};

use crate::{
    AdapterError, HomeDeleteReceipt, HomeFinalityReceipt, HomeProvisionReceipt,
    HomeVolumeAttachment, HomeVolumePolicy, HomeVolumeReceipt, HomeVolumeRequest, HomeVolumeScope,
    HomeVolumeStore, Result,
};

#[derive(Clone)]
struct Route {
    store: Arc<dyn HomeVolumeStore>,
    policy: HomeVolumePolicy,
    scope: HomeVolumeScope,
}

/// Local historical homes and remote native homes coexist. A missing route is
/// unavailable; the router never probes a different cluster after any failure.
#[derive(Clone)]
pub struct RoutedHomeVolumes {
    local: Option<Route>,
    native: Option<Route>,
}

type ConfiguredStore = (Arc<dyn HomeVolumeStore>, HomeVolumePolicy);

impl RoutedHomeVolumes {
    // formal: core — Validate the supplied stores and reject missing or conflicting provider scopes. | Provider allocation scope | Read and validate each original scope in local then native order before the checked pairing rule. | cma_sandbox_contract::home_routing::check_home_provider_scopes
    pub fn new(local: Option<ConfiguredStore>, native: Option<ConfiguredStore>) -> Result<Self> {
        let route = |value: ConfiguredStore| -> Result<Route> {
            let (store, policy) = value;
            policy.validate()?;
            let scope = store
                .allocation_scope()
                .ok_or_else(|| rejected("configured home store has no allocation authority"))?;
            scope.validate()?;
            Ok(Route {
                store,
                policy,
                scope,
            })
        };
        let value = Self {
            local: local.map(route).transpose()?,
            native: native.map(route).transpose()?,
        };
        check_home_provider_scopes(
            value.local.as_ref().map(|route| route.scope.as_str()),
            value.native.as_ref().map(|route| route.scope.as_str()),
        )
        .map_err(rejected)?;
        Ok(value)
    }

    /// Pure planning only. The caller must persist this result before any
    /// allocation, native claim, or runtime dispatch. An existing scoped request
    /// is never repinned to a new policy or another cluster.
    // formal: core — Reserve only against the originally selected or recorded provider. | Home request validation and provider scope recognition | Validate the request and resolve the requested provider before checking the retained scope with the original lookup. | cma_sandbox_contract::home_routing::classify_home_reservation
    pub fn reserve_for(
        &self,
        native: bool,
        request: &HomeVolumeRequest,
    ) -> Result<HomeVolumeRequest> {
        request.validate()?;
        let route = self.selected(native)?;
        match classify_home_reservation(
            request.scope.as_ref().map(HomeVolumeScope::as_str),
            native,
            || self.is_native(request),
        )? {
            HomeReservation::AssignScope => {
                let mut reserved = request.clone();
                reserved.policy = route.policy.clone();
                reserved.scope = Some(route.scope.clone());
                reserved.validate()?;
                Ok(reserved)
            }
            HomeReservation::KeepScope => Ok(request.clone()),
            HomeReservation::ConflictingProvider => Err(rejected(
                "home allocation conflicts with its recorded runtime provider",
            )),
        }
    }

    /// An unscoped historical native home is valid only when both routes
    /// explicitly recognize the same original API/namespace authority.
    // formal: core — Pass the exact local scope to the configured native store before allowing legacy sharing. | Provider scope recognition | Preserve both configured routes and ask the native store about the retained local scope. | cma_sandbox_contract::home_routing::shared_legacy_home_scope
    pub(crate) fn shares_legacy_authority(&self) -> bool {
        shared_legacy_home_scope(
            self.local.as_ref().map(|local| &local.scope),
            self.native.as_ref(),
            |scope, native| native.store.accepts_scope(scope),
        )
    }

    // formal: core — Validate the request, keep the historical local path and resolve a scoped Home against the configured authorities. | Provider scope recognition | Pass the original scope to each provider only when the checked rule asks. | cma_sandbox_contract::home_routing::scoped_home_is_native
    pub fn is_native(&self, request: &HomeVolumeRequest) -> Result<bool> {
        request.validate()?;
        match &request.scope {
            None => {
                self.selected(false)?;
                Ok(false)
            }
            Some(scope) => scoped_home_is_native(
                || {
                    self.local
                        .as_ref()
                        .is_some_and(|route| route.store.accepts_scope(scope))
                },
                || {
                    self.native
                        .as_ref()
                        .is_some_and(|route| route.store.accepts_scope(scope))
                },
            )
            .ok_or_else(|| rejected("recorded home storage authority is not configured")),
        }
    }

    fn selected(&self, native: bool) -> Result<&Route> {
        (if native { &self.native } else { &self.local })
            .as_ref()
            .ok_or_else(|| {
                AdapterError::Unavailable("recorded home storage provider is unavailable".into())
            })
    }

    fn route(&self, request: &HomeVolumeRequest) -> Result<&Route> {
        self.selected(self.is_native(request)?)
    }

    // formal: core — Require the routed provider to recognize the scope in the validated original receipt. | Provider scope recognition | Resolve the attachment's original route before asking its store about the exact receipt scope. | cma_sandbox_contract::home_routing::check_original_home_scope
    fn original_route(&self, original: &HomeProvisionReceipt) -> Result<&Route> {
        original.validate()?;
        let route = self.route(&original.home().request)?;
        check_original_home_scope(original.provider_scope(), |scope| {
            route.store.accepts_scope(scope)
        })
        .map_err(rejected)?;
        Ok(route)
    }
}

#[async_trait::async_trait]
impl HomeVolumeStore for RoutedHomeVolumes {
    async fn confirm_allocation_absent(&self, home: &HomeVolumeAttachment) -> Result<()> {
        home.validate_for(&home.request.sandbox_id)?;
        self.route(&home.request)?
            .store
            .confirm_allocation_absent(home)
            .await
    }

    fn accepts_scope(&self, scope: &HomeVolumeScope) -> bool {
        // Recognize retained authorities as well as each store's current scope.
        // Allocation still requires an explicit provider through reserve_for.
        [&self.local, &self.native]
            .into_iter()
            .flatten()
            .any(|route| route.store.accepts_scope(scope))
    }

    async fn inventory(&self) -> Result<Vec<HomeVolumeAttachment>> {
        let mut cursor = inventory::Cursor::new(self.clone());
        loop {
            if let Some(items) = crate::InventoryCursor::advance(&mut cursor).await? {
                return Ok(items);
            }
        }
    }

    fn inventory_cursor(&self) -> Option<Box<dyn crate::InventoryCursor<HomeVolumeAttachment>>> {
        Some(Box::new(inventory::Cursor::new(self.clone())))
    }

    async fn prepare(&self, request: &HomeVolumeRequest) -> Result<HomeVolumeReceipt> {
        let receipt = self.route(request)?.store.prepare(request).await?;
        receipt.validate_for(request)?;
        Ok(receipt)
    }

    async fn verify(&self, attachment: &HomeVolumeAttachment) -> Result<()> {
        attachment.validate_for(&attachment.request.sandbox_id)?;
        self.route(&attachment.request)?
            .store
            .verify(attachment)
            .await
    }

    async fn remove_captures(&self, attachment: &HomeVolumeAttachment) -> Result<()> {
        attachment.validate_for(&attachment.request.sandbox_id)?;
        self.route(&attachment.request)?
            .store
            .remove_captures(attachment)
            .await
    }

    async fn remove(
        &self,
        request: &HomeVolumeRequest,
        receipt: Option<&HomeVolumeReceipt>,
    ) -> Result<()> {
        if let Some(receipt) = receipt {
            receipt.validate_for(request)?;
        }
        self.route(request)?.store.remove(request, receipt).await
    }

    async fn plan_dispatch<'a>(
        &'a self,
        request: &'a HomeVolumeRequest,
        operation: &'a str,
    ) -> Result<crate::HomePreparation<'a>> {
        self.route(request)?
            .store
            .plan_dispatch(request, operation)
            .await
    }

    // formal: core — Validate the returned receipt and require the exact Home request and Create operation. | Provider Create effect | Use the original routed store and compare both acknowledgement coordinates. | cma_sandbox_contract::home_routing::home_acknowledgement_matches
    async fn prepare_receipted(
        &self,
        request: &HomeVolumeRequest,
        operation_id: &str,
    ) -> Result<HomeProvisionReceipt> {
        let receipt = self
            .route(request)?
            .store
            .prepare_receipted(request, operation_id)
            .await?;
        self.original_route(&receipt)?;
        if !home_acknowledgement_matches(receipt.operation_id(), operation_id, || {
            receipt.home().request == *request
        }) {
            return Err(rejected(
                "home creation acknowledgement belongs to another request",
            ));
        }
        Ok(receipt)
    }

    // formal: core — Validate the returned receipt and require the original provision and Delete operation. | Provider Delete effect | Use the original routed store and compare both acknowledgement coordinates. | cma_sandbox_contract::home_routing::home_acknowledgement_matches
    async fn delete_original_home(
        &self,
        original: &HomeProvisionReceipt,
        operation_id: &str,
    ) -> Result<HomeDeleteReceipt> {
        let receipt = self
            .original_route(original)?
            .store
            .delete_original_home(original, operation_id)
            .await?;
        receipt.validate()?;
        if !home_acknowledgement_matches(receipt.operation_id(), operation_id, || {
            receipt.original() == original
        }) {
            return Err(rejected(
                "home deletion acknowledgement belongs to another allocation",
            ));
        }
        Ok(receipt)
    }

    // formal: core — Validate the returned absence reply before correlating the complete Delete acknowledgement. | Provider absence observation | Use the validated original route and compare every retained Delete field. | cma_sandbox_contract::home_routing::check_home_finality_acknowledgement
    async fn observe_home_finality(
        &self,
        delete: &HomeDeleteReceipt,
    ) -> Result<HomeFinalityReceipt> {
        delete.validate()?;
        let receipt = self
            .original_route(delete.original())?
            .store
            .observe_home_finality(delete)
            .await?;
        receipt.validate()?;
        check_home_finality_acknowledgement(|| receipt.acknowledged_delete() == delete)
            .map_err(rejected)?;
        Ok(receipt)
    }
}

fn rejected(message: &str) -> AdapterError {
    AdapterError::Rejected(message.into())
}

#[cfg(test)]
#[path = "home_volume_router_tests.rs"]
mod tests;

#[path = "home_volume_inventory.rs"]
mod inventory;

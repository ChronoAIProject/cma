use std::sync::Arc;
use tokio::sync::OnceCell;

use crate::{
    provider_client::OpenSandboxHttp,
    provider_client_policy::{
        CleanupDeleteRoute, cleanup_authority_allows, cleanup_delete_route, cleanup_preflight,
    },
};

use cma_runtime_wire::runtime::RuntimeHandle;
use cma_sandbox_contract::error::{AdapterError, Result as AdapterResult};

use super::model::{ProviderEndpoint, ProviderError, ProviderSandbox, ProviderSandboxRequest};
use super::reclaimer::CapturedSandbox;
use super::reclaimer_api::BatchSandboxReclaimer;

/// Provider deletion authority captured by the client before link retirement.
/// The client and route are fixed when captured.
pub struct ProviderDeleteTarget<'a> {
    client: &'a SandboxClient,
    route: DeleteRoute,
}

impl ProviderDeleteTarget<'_> {
    // formal: blocked — Consume the captured route on its original client. | Kubernetes and OpenSandbox HTTP | Delegate to the original cleanup check and captured deletion. | provider::reclaimer_tests::fenced_client_never_falls_back_to_provider_delete_after_identity_change
    pub async fn delete(self) -> Result<(), ProviderError> {
        self.client.delete_captured(self.route).await
    }
}

enum DeleteRoute {
    Fenced {
        reclaimer: Box<BatchSandboxReclaimer>,
        captured: CapturedSandbox,
    },
    Unfenced(RuntimeHandle),
}

/// Thin client over the OpenSandbox lifecycle API.
#[derive(Clone)]
pub struct SandboxClient {
    http: OpenSandboxHttp,
    reclaimer: Option<BatchSandboxReclaimer>,
    cleanup_authority: Option<Arc<OnceCell<()>>>,
}

impl SandboxClient {
    // formal: blocked — Return the original configured finality reclaimer. | Tokio OnceCell and provider cleanup authority | Require cleanup_authority_allows before selecting the configured reclaimer. | provider::tests::deferred_cleanup_authority_gates_create_and_discovery_across_clones
    pub fn finality_reclaimer(&self) -> AdapterResult<&BatchSandboxReclaimer> {
        self.require_cleanup_authority()?;
        match cleanup_delete_route(self.reclaimer.as_ref(), ()) {
            CleanupDeleteRoute::Fenced(reclaimer, ()) => Ok(reclaimer),
            CleanupDeleteRoute::Unfenced(()) => Err(AdapterError::Unsupported(
                "fenced provider finality is not configured".into(),
            )),
        }
    }
    // formal: blocked — Construct the same public provider client. | Sandbox Adapter OpenSandboxHttp and reqwest | Preserve the original provider transport configuration and initially unset cleanup authority. | provider::tests::provider_client_never_places_its_key_in_the_base_url
    pub fn new(base_url: impl Into<String>, api_key: impl Into<String>) -> Self {
        Self {
            http: OpenSandboxHttp::new(base_url, api_key),
            reclaimer: None,
            cleanup_authority: None,
        }
    }

    #[cfg(test)]
    #[must_use]
    // formal: no decision — Install the explicit fixture reclaimer and preserve the undeferred route.
    pub(super) fn with_reclaimer(mut self, reclaimer: BatchSandboxReclaimer) -> Self {
        self.reclaimer = Some(reclaimer);
        self.cleanup_authority = None;
        self
    }

    /// Defer the cleanup authority check to the supervisor of this client.
    #[must_use]
    // formal: no decision — Install the configured reclaimer and a fresh unverified shared cell.
    pub fn with_deferred_cleanup_authority(mut self, reclaimer: BatchSandboxReclaimer) -> Self {
        self.reclaimer = Some(reclaimer);
        self.cleanup_authority = Some(Arc::new(OnceCell::new()));
        self
    }

    // formal: blocked — Verify the installed cleanup authority once across clones. | Tokio OnceCell and Kubernetes preflight | Use cleanup_preflight to select the original authority and reclaimer, retaining their exact preflight result. | provider::tests::deferred_cleanup_authority_gates_create_and_discovery_across_clones
    pub async fn verify_cleanup_authority(&self) -> Result<(), ProviderError> {
        let Some((authority, reclaimer)) =
            cleanup_preflight(self.cleanup_authority.as_ref(), self.reclaimer.as_ref())
        else {
            return Err(ProviderError::Unreachable(
                "deferred OpenSandbox cleanup authority is not configured".into(),
            ));
        };
        authority
            .get_or_try_init(|| reclaimer.preflight_cleanup_authority())
            .await?;
        Ok(())
    }

    // formal: blocked — Gate provider effects on the original cleanup verification. | Tokio OnceCell and Sandbox Adapter cleanup_authority_allows | Read actual verification presence and apply the checked admission rule before any provider request. | provider::tests::deferred_cleanup_authority_gates_create_and_discovery_across_clones
    fn require_cleanup_authority(&self) -> Result<(), ProviderError> {
        let verification = self
            .cleanup_authority
            .as_ref()
            .map(|proof| proof.get().is_some());
        if !cleanup_authority_allows(verification) {
            return Err(ProviderError::Unreachable(
                "OpenSandbox cleanup authority verification is pending".into(),
            ));
        }
        Ok(())
    }

    // formal: no decision — Borrow the same configured provider URL.
    pub fn base_url(&self) -> &str {
        self.http.base_url()
    }

    // formal: no decision — Borrow the same provider header name and credential.
    pub fn auth_header(&self) -> (&'static str, &str) {
        self.http.auth_header()
    }

    // formal: blocked — Submit one bounded provider creation. | Sandbox Adapter OpenSandboxHttp and reqwest | Apply the original cleanup and bounded creation checks then return the original accepted Sandbox. | provider::tests::provider_lifecycle_uses_published_paths_and_header_authentication
    pub async fn create(
        &self,
        request: &ProviderSandboxRequest,
    ) -> Result<ProviderSandbox, ProviderError> {
        self.create_receipted(request)
            .await
            .map(|(sandbox, _)| sandbox)
    }

    // formal: blocked — Keep cleanup authority ahead of receipt creation. | Tokio OnceCell and Sandbox Adapter OpenSandboxHttp | Require the original authority and preserve the same provider reply and its digest. | provider::tests::provider_create_receipt_hashes_actual_successful_response_bytes
    pub async fn create_receipted(
        &self,
        request: &ProviderSandboxRequest,
    ) -> Result<(ProviderSandbox, String), ProviderError> {
        self.require_cleanup_authority()?;
        self.http.create_receipted(request).await
    }

    // formal: blocked — Read the original named Sandbox. | Tokio OnceCell and Sandbox Adapter OpenSandboxHttp | Apply the original cleanup admission before the named GET. | provider::tests::provider_hash_label_encoding_is_reversible_on_create_get_and_list
    pub async fn get(&self, id: &str) -> Result<ProviderSandbox, ProviderError> {
        self.require_cleanup_authority()?;
        self.http.get(id).await
    }

    // formal: blocked — Read the endpoint after original cleanup verification. | Tokio OnceCell and Sandbox Adapter OpenSandboxHttp | Keep pending cleanup ahead of the proxied endpoint request. | provider::tests::deferred_cleanup_authority_gates_create_and_discovery_across_clones
    pub async fn endpoint(&self, id: &str, port: u16) -> Result<ProviderEndpoint, ProviderError> {
        self.require_cleanup_authority()?;
        self.http.endpoint(id, port).await
    }

    /// Follow every advertised page or refuse the whole inventory.
    // formal: blocked — Read the original complete provider inventory. | Tokio OnceCell and Sandbox Adapter OpenSandboxHttp | Require original cleanup admission before the bounded pagination. | provider::tests::provider_lifecycle_uses_published_paths_and_header_authentication
    pub async fn list(&self) -> Result<Vec<ProviderSandbox>, ProviderError> {
        self.require_cleanup_authority()?;
        self.http.list().await
    }

    // formal: blocked — Capture the original fenced deletion target or retain the unfenced handle. | Kubernetes capture and Sandbox Adapter cleanup_delete_route | Require cleanup admission and never replace an absent or failed fenced capture with an unfenced handle. | provider::reclaimer_tests::fenced_client_never_falls_back_to_provider_delete_after_identity_change
    pub async fn capture_delete_target(
        &self,
        handle: &RuntimeHandle,
    ) -> Result<Option<ProviderDeleteTarget<'_>>, ProviderError> {
        self.require_cleanup_authority()?;
        match cleanup_delete_route(self.reclaimer.as_ref(), handle) {
            CleanupDeleteRoute::Fenced(reclaimer, handle) => Ok(reclaimer
                .capture(handle)
                .await?
                .map(|captured| ProviderDeleteTarget {
                    client: self,
                    route: DeleteRoute::Fenced {
                        reclaimer: Box::new(reclaimer.clone()),
                        captured,
                    },
                })),
            CleanupDeleteRoute::Unfenced(handle) => Ok(Some(ProviderDeleteTarget {
                client: self,
                route: DeleteRoute::Unfenced(handle.clone()),
            })),
        }
    }

    // formal: blocked — Dispatch exactly the captured deletion variant. | Kubernetes and Sandbox Adapter OpenSandboxHttp | Apply cleanup admission and use only the original captured authority or the original unfenced handle. | provider::reclaimer_tests::fenced_client_never_falls_back_to_provider_delete_after_identity_change
    async fn delete_captured(&self, route: DeleteRoute) -> Result<(), ProviderError> {
        self.require_cleanup_authority()?;
        match route {
            DeleteRoute::Fenced {
                reclaimer,
                captured,
            } => reclaimer.delete(captured).await,
            DeleteRoute::Unfenced(handle) => self.http.delete_unfenced(&handle).await,
        }
    }

    // formal: blocked — Resolve the original target before sending any deletion. | Kubernetes capture and Sandbox Adapter OpenSandboxHttp | Preserve capture errors, allow absence and dispatch a captured identity only once. | provider::reclaimer_tests::fenced_client_never_falls_back_to_provider_delete_after_identity_change
    pub async fn delete(&self, handle: &RuntimeHandle) -> Result<(), ProviderError> {
        let Some(target) = self.capture_delete_target(handle).await? else {
            return Ok(());
        };
        target.delete().await
    }
}

//! Durable home allocation requests; physical storage belongs to the adapter.

use crate::home_port_rules::{self, HomePreparationPlan, HomePreparationStep};
use crate::{AdapterError, NativePoolClaimRequest, Result};

pub use cma_runtime_wire::home_volume::{
    HomeVolumeMode, HomeVolumePolicy, HomeVolumeRequest, HomeVolumeScope,
};

pub type HomeVolumeReceipt =
    cma_runtime_wire::home_volume::HomeVolumeReceipt<NativePoolClaimRequest>;
pub type HomeVolumeAttachment =
    cma_runtime_wire::home_volume::HomeVolumeAttachment<NativePoolClaimRequest>;

/// Exact native home and allocation observed absent by its provider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeHomeFinality {
    home: HomeVolumeAttachment,
}

impl NativeHomeFinality {
    // formal: no decision — Borrow the exact retained Home.
    pub fn home(&self) -> &HomeVolumeAttachment {
        &self.home
    }
}

/// The scoped reads have finished. Only the first dispatcher may poll the POST.
pub type HomePreparation<'a> = HomePreparationPlan<
    HomeVolumeReceipt,
    futures_util::future::BoxFuture<
        'a,
        Result<(HomeVolumeReceipt, Option<crate::HomeProvisionReceipt>)>,
    >,
>;

impl HomePreparation<'_> {
    // formal: blocked — Finish the original preparation through its checked dispatch step. | Deferred provider Future | Poll only the original admitted POST; existing receipt returns without a send. | provider::home_volumes_api::original_claim::tests::original_home_creation_requires_actual_post_acknowledgement
    pub async fn finish(self) -> Result<(HomeVolumeReceipt, Option<crate::HomeProvisionReceipt>)> {
        match home_port_rules::home_preparation_route(self, true) {
            HomePreparationStep::Return(receipt) => Ok((receipt, None)),
            HomePreparationStep::Poll(post) => post.await,
            HomePreparationStep::Withhold => Err(AdapterError::Unavailable(
                "original Home POST is unresolved".into(),
            )),
        }
    }

    // formal: blocked — Return the original observed receipt or refuse unresolved Create. | Deferred provider Future | home_preparation_route with false withholds the POST without polling it. | provider::home_volumes_api::original_claim::tests::replay_reads_only_the_scoped_pvc_including_on_absence_and_errors
    pub fn observed(self) -> Result<HomeVolumeReceipt> {
        match home_port_rules::home_preparation_route(self, false) {
            HomePreparationStep::Return(receipt) => Ok(receipt),
            HomePreparationStep::Poll(_) | HomePreparationStep::Withhold => Err(
                AdapterError::Unavailable("original Home POST is unresolved".into()),
            ),
        }
    }
}

/// Control-plane storage effects. Runtime teardown alone never releases a home.
#[async_trait::async_trait]
pub trait HomeVolumeStore: Send + Sync {
    /// Prove the original allocation is absent, without changing provider state.
    // formal: no decision — Return the fixed unsupported absence observation.
    async fn confirm_allocation_absent(&self, _home: &HomeVolumeAttachment) -> Result<()> {
        Err(AdapterError::Unsupported(
            "exact allocation absence is unavailable".into(),
        ))
    }

    /// Read-only settlement for a native controller-owned home.
    /// The recorded scope, Claim, Sandbox and storage UIDs travel with the proof.
    // formal: blocked — Observe exact native Home finality after the original scope checks. | Typed Home validation and asynchronous provider absence | Use native_finality_scope and home_scope_observed on the actual scope and provider outcome before absence; return the original Home. | home_volume_router::tests::unknown_ambiguous_missing_and_conflicting_home_authority_never_falls_back
    async fn observe_native_home_finality(
        &self,
        home: &HomeVolumeAttachment,
    ) -> Result<NativeHomeFinality> {
        home.validate_for(&home.request.sandbox_id)?;
        let scope = home_port_rules::native_finality_scope(
            home.request.policy.is_native_vct(),
            home.request.scope.as_ref(),
        );
        if !home_port_rules::home_scope_observed(scope.map(|scope| self.accepts_scope(scope))) {
            return Err(invalid(
                "native home finality has no matching provider scope",
            ));
        }
        self.confirm_allocation_absent(home).await?;
        Ok(NativeHomeFinality { home: home.clone() })
    }

    // formal: no decision — Return the fixed unsupported original deletion.
    async fn delete_original_home(
        &self,
        _original: &crate::HomeProvisionReceipt,
        _operation_id: &str,
    ) -> Result<crate::HomeDeleteReceipt> {
        Err(AdapterError::Unsupported(
            "exact original home deletion is unavailable".into(),
        ))
    }
    // formal: no decision — Return the fixed unsupported original absence observation.
    async fn observe_home_finality(
        &self,
        _delete: &crate::HomeDeleteReceipt,
    ) -> Result<crate::HomeFinalityReceipt> {
        Err(AdapterError::Unsupported(
            "original home claim absence is unavailable".into(),
        ))
    }
    // formal: no decision — Return the fixed unsupported original creation acknowledgement.
    async fn prepare_receipted(
        &self,
        _request: &HomeVolumeRequest,
        _operation_id: &str,
    ) -> Result<crate::HomeProvisionReceipt> {
        Err(AdapterError::Unsupported(
            "original home creation acknowledgement is unavailable".into(),
        ))
    }
    /// Optional evidence capability. Absence never grants deletion provenance.
    // formal: no decision — Return the original absent optional authority.
    fn allocation_scope(&self) -> Option<HomeVolumeScope> {
        None
    }
    /// Historical authorities accepted by an explicit migration router.
    // formal: blocked — Compare the exact current scope with the original requested scope. | Provider allocation_scope and Wire scope borrow | Pass both raw authority strings and actual absence to home_scope_matches. | home_volume_router::tests::unknown_ambiguous_missing_and_conflicting_home_authority_never_falls_back
    fn accepts_scope(&self, scope: &HomeVolumeScope) -> bool {
        let observed = self.allocation_scope();
        home_port_rules::home_scope_matches(
            observed.as_ref().map(HomeVolumeScope::as_str),
            scope.as_str(),
        )
    }
    /// Complete, validated inventory in this controller's storage scope.
    async fn inventory(&self) -> Result<Vec<HomeVolumeAttachment>>;

    /// Optional incremental discovery for bounded background maintenance.
    /// Production stores checkpoint every external read; small in-memory
    /// implementations may retain the existing single-operation inventory.
    // formal: no decision — Return the original absent incremental cursor.
    fn inventory_cursor(&self) -> Option<Box<dyn crate::InventoryCursor<HomeVolumeAttachment>>> {
        None
    }
    /// Complete read-only preparation before the worker claims a single send.
    // formal: blocked — Defer exactly the original provider preparation. | Boxed asynchronous provider effect | Return the original Create future; no preparation is polled during planning. | home_volume_router::tests::cold_native_intent_survives_lost_response_reopen_and_seed_configuration_change
    async fn plan_dispatch<'a>(
        &'a self,
        request: &'a HomeVolumeRequest,
        _operation: &'a str,
    ) -> Result<HomePreparation<'a>> {
        Ok(HomePreparation::Create(Box::pin(async move {
            Ok((self.prepare(request).await?, None))
        })))
    }
    async fn prepare(&self, request: &HomeVolumeRequest) -> Result<HomeVolumeReceipt>;
    async fn verify(&self, attachment: &HomeVolumeAttachment) -> Result<()>;
    /// Release snapshot/export resources after all capture workers have stopped.
    /// Providers without disk snapshot support have no dependent resources.
    // formal: blocked — Qualify the original supplied attachment receipt. | Typed Home receipt validation | Forward the exact original request and receipt. | home_volume_router::tests::warm_adopted_pvc_and_legacy_unattached_home_keep_original_cluster_on_release
    async fn remove_captures(&self, attachment: &HomeVolumeAttachment) -> Result<()> {
        attachment.receipt.validate_for(&attachment.request)
    }
    async fn remove(
        &self,
        request: &HomeVolumeRequest,
        receipt: Option<&HomeVolumeReceipt>,
    ) -> Result<()>;
}

// formal: no decision — Construct the original typed rejection.
fn invalid(detail: &str) -> AdapterError {
    AdapterError::Rejected(detail.into())
}

//! Native-pool provider and routed home fakes for the quarantined home suite.

use super::*;
use layer3_adapter::agent_sandbox::{
    NativePoolBinding, NativePoolClaim, NativePoolClaimRequest, NativePoolCleanup,
    NativePoolConfiguration, NativePoolControl, NativePoolSpec, NativePoolStatus,
};
use layer3_adapter::hosted::HostedBackend;
use layer3_adapter::provider::ProviderSandboxRequest;
use layer3_adapter::wire::{RequestFrame, ResponseFrame};
use layer3_adapter::{InventoryCursor, Result, RuntimeHandle, RuntimeObservation};

pub(super) struct Provider {
    pub(super) claims: Arc<Mutex<Vec<NativePoolClaim>>>,
    pub(super) runtimes: Mutex<Vec<RuntimeObservation>>,
}

struct ClaimCursor(Arc<Mutex<Vec<NativePoolClaim>>>);
#[async_trait::async_trait]
impl InventoryCursor<NativePoolClaim> for ClaimCursor {
    async fn advance(&mut self) -> Result<Option<Vec<NativePoolClaim>>> {
        Ok(Some(self.0.lock().await.clone()))
    }
}

#[derive(Clone)]
pub(super) struct RoutedHomes(pub(super) Arc<Homes>);

#[async_trait::async_trait]
impl InventoryCursor<HomeVolumeAttachment> for RoutedHomes {
    async fn advance(&mut self) -> Result<Option<Vec<HomeVolumeAttachment>>> {
        self.0.inventory().await.map(Some)
    }
}

#[async_trait::async_trait]
impl HomeVolumeStore for RoutedHomes {
    fn inventory_cursor(&self) -> Option<Box<dyn InventoryCursor<HomeVolumeAttachment>>> {
        Some(Box::new(self.clone()))
    }
    async fn inventory(&self) -> Result<Vec<HomeVolumeAttachment>> {
        self.0.inventory().await
    }
    async fn prepare(&self, request: &HomeVolumeRequest) -> Result<HomeVolumeReceipt> {
        self.0.prepare(request).await
    }
    async fn verify(&self, attachment: &HomeVolumeAttachment) -> Result<()> {
        self.0.verify(attachment).await
    }
    async fn remove(
        &self,
        request: &HomeVolumeRequest,
        receipt: Option<&HomeVolumeReceipt>,
    ) -> Result<()> {
        self.0.remove(request, receipt).await
    }
}

#[async_trait::async_trait]
impl HostedBackend for Provider {
    fn native_pools(&self) -> Option<&dyn NativePoolControl> {
        Some(self)
    }
    fn native_pools_for_home(
        &self,
        home: &HomeVolumeRequest,
    ) -> Result<Option<&dyn NativePoolControl>> {
        Ok(home.policy.is_native_vct().then_some(self))
    }
    async fn inventory(&self) -> Result<Vec<RuntimeObservation>> {
        Ok(self.runtimes.lock().await.clone())
    }
    async fn reclaim(&self, observed: &RuntimeObservation) -> Result<()> {
        self.runtimes
            .lock()
            .await
            .retain(|runtime| runtime != observed);
        Ok(())
    }
    async fn provision(&self, _: ProviderSandboxRequest) -> Result<RuntimeHandle> {
        panic!("startup does not provision runtimes")
    }
    async fn exchange(&self, _: &RuntimeHandle, _: RequestFrame) -> Result<ResponseFrame> {
        panic!("the fixture has no live process")
    }
    async fn teardown(&self, _: &RuntimeHandle) -> Result<()> {
        panic!("the fixture has no live process")
    }
}

#[async_trait::async_trait]
impl NativePoolControl for Provider {
    fn claim_inventory_cursor(&self) -> Option<Box<dyn InventoryCursor<NativePoolClaim>>> {
        Some(Box::new(ClaimCursor(self.claims.clone())))
    }
    async fn inventory_claims(&self) -> Result<Vec<NativePoolClaim>> {
        Ok(self.claims.lock().await.clone())
    }
    async fn reclaim_claim(&self, claim: &NativePoolClaim) -> Result<()> {
        self.claims
            .lock()
            .await
            .retain(|retained| retained != claim);
        Ok(())
    }
    async fn cleanup_retained_home(&self, _: &HomeVolumeAttachment) -> Result<()> {
        panic!("the quarantined native home must stay in custody")
    }
    fn plan(&self, _: &NativePoolSpec) -> Result<NativePoolConfiguration> {
        panic!("startup does not plan pool capacity")
    }
    async fn configure_planned(
        &self,
        _: &NativePoolConfiguration,
        _: u32,
    ) -> Result<NativePoolStatus> {
        panic!("startup does not configure pools in this fixture")
    }
    async fn inventory(&self) -> Result<Vec<NativePoolStatus>> {
        Ok(Vec::new())
    }
    async fn resize(&self, _: &NativePoolBinding, _: u32) -> Result<NativePoolStatus> {
        panic!("startup does not resize pools in this fixture")
    }
    async fn claim(&self, _: &NativePoolClaimRequest) -> Result<NativePoolClaim> {
        panic!("startup does not allocate claims")
    }
    async fn observe_claim(&self, claim: &NativePoolClaim) -> Result<NativePoolClaim> {
        Ok(claim.clone())
    }
    async fn adopt_home(&self, _: &NativePoolClaim) -> Result<HomeVolumeAttachment> {
        panic!("startup does not adopt a quarantined home")
    }
    async fn plan_cleanup(&self, _: &NativePoolCleanup) -> Result<NativePoolCleanup> {
        panic!("startup reaches cleanup through the original claim")
    }
    async fn cleanup(&self, _: &NativePoolCleanup) -> Result<()> {
        panic!("startup reaches cleanup through the original claim")
    }
}

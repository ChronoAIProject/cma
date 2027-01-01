use crate::store::sandbox_mongo::MongoSandboxStore;
use cma_pools::{
    prepared_home_authority, prepared_runtime_authority, PreparedHomeEvidence, PreparedNativeClaim,
    PreparedRuntimeHome,
};
use layer2_core::sandbox::SandboxStoreError;
use layer2_core::SandboxId;
use layer3_adapter::HomeVolumeRequest;

impl MongoSandboxStore {
    pub(in crate::store) async fn native_prepared_home_reservation(
        &self,
        id: &SandboxId,
    ) -> Result<Option<layer2_core::sandbox::SandboxHome>, SandboxStoreError> {
        let Some(record) = self.native_prepared_record(id).await? else {
            return Ok(None);
        };
        Ok(record
            .payload
            .state
            .owns_runtime()
            .then_some(record.payload.home)
            .flatten()
            .map(|home| *home))
    }
    // formal: blocked — MongoDB readback provides the persisted state and Home, with full HomeVolumeRequest equality, to prepared_home_authority. | native_prepared_atomic_lifecycle_claim_is_exclusive_replayable_and_preserves_authority
    pub(in crate::store) async fn native_prepared_home_authority(
        &self,
        request: &HomeVolumeRequest,
    ) -> Result<bool, SandboxStoreError> {
        let id = SandboxId(request.sandbox_id.clone());
        let record = match self.native_prepared_record(&id).await {
            Ok(Some(record)) => record,
            Ok(None) => return Ok(false),
            Err(error) if self.hold_corrupt_reservation(&self.native_prepared, &id, &error) => {
                return Ok(true)
            }
            Err(error) => return Err(error),
        };
        Ok(prepared_home_authority(
            record.payload.state,
            record
                .payload
                .home
                .as_ref()
                .map(|home| PreparedHomeEvidence {
                    released: home.released,
                    request_matches: home.request == *request,
                }),
        ))
    }
    // formal: blocked — MongoDB readback provides the persisted reservation and native Home fields to prepared_runtime_authority. | native_prepared_atomic_lifecycle_claim_is_exclusive_replayable_and_preserves_authority
    pub(in crate::store) async fn native_prepared_runtime_authority(
        &self,
        id: &SandboxId,
        generation: u64,
        runtime_id: &str,
    ) -> Result<bool, SandboxStoreError> {
        let record = match self.native_prepared_record(id).await {
            Ok(Some(record)) => record,
            Ok(None) => return Ok(false),
            Err(error) if self.hold_corrupt_reservation(&self.native_prepared, id, &error) => {
                return Ok(true)
            }
            Err(error) => return Err(error),
        };
        Ok(prepared_runtime_authority(
            record.payload.state,
            generation,
            record
                .payload
                .home
                .as_ref()
                .map(|home| PreparedRuntimeHome {
                    released: home.released,
                    receipt_present: home.receipt.is_some(),
                    native_claim: home.native_pool.as_ref().map(|native| PreparedNativeClaim {
                        cleaned: native.cleaned,
                        claim_present: native.claim.is_some(),
                    }),
                }),
            record
                .payload
                .runtime
                .as_ref()
                .map(|runtime| runtime.runtime_id.as_str()),
            runtime_id,
        ))
    }
}

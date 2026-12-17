//! The bridge's provider mutation permits, recorded on the target row.
use layer2_core::warm_pool::{PermitAdmission, PoolMutationPermit};

use super::{map_store_err, WarmPoolV2StoreBridge};
use crate::warm_pools_v2::ports::{MutationRequest, WarmPoolV2Error};

impl WarmPoolV2StoreBridge {
    pub(super) async fn admit_permit(
        &self,
        request: &MutationRequest<'_>,
    ) -> Result<PermitAdmission, WarmPoolV2Error> {
        self.permits
            .admit_mutation(
                request.pool_id,
                request.lease,
                request.permit,
                request.margin_ms,
                request.now_ms,
            )
            .await
            .map_err(map_store_err)
    }

    pub(super) async fn settle_permit(
        &self,
        pool_id: &str,
        permit_id: &str,
    ) -> Result<bool, WarmPoolV2Error> {
        self.permits
            .settle_mutation(pool_id, permit_id)
            .await
            .map_err(map_store_err)
    }

    pub(super) async fn recorded_permit(
        &self,
        pool_id: &str,
    ) -> Result<Option<PoolMutationPermit>, WarmPoolV2Error> {
        self.permits
            .mutation_permit(pool_id)
            .await
            .map_err(map_store_err)
    }
}

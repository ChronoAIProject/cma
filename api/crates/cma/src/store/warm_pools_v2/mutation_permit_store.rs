//! Adapt Pools mutation permit responses to the existing Warm Pool store API.

use async_trait::async_trait;
use cma_pools::{
    mutation_permit_bridge::MutationPermitStore,
    warm_pool::{PermitAdmission, PoolMutationPermit, PoolOpLease},
    PoolMutationPermitError,
};

use super::{MongoWarmPoolV2Store, WarmPoolV2StoreError};

impl From<PoolMutationPermitError> for WarmPoolV2StoreError {
    // formal: no decision — Keep the original driver error or BSON refusal field.
    fn from(error: PoolMutationPermitError) -> Self {
        match error {
            PoolMutationPermitError::Mongo(error) => Self::Mongo(error),
            PoolMutationPermitError::Invalid(field) => Self::Invalid(field),
        }
    }
}

#[async_trait]
impl MutationPermitStore for MongoWarmPoolV2Store {
    type Error = WarmPoolV2StoreError;

    // formal: no decision — Forward the original pool, lease, permit and times and preserve the store error.
    async fn admit_mutation(
        &self,
        pool_id: &str,
        lease: &PoolOpLease,
        permit: &PoolMutationPermit,
        margin_ms: i64,
        now_ms: i64,
    ) -> Result<PermitAdmission, Self::Error> {
        Ok(self
            .pools
            .admit_mutation(pool_id, lease, permit, margin_ms, now_ms)
            .await?)
    }

    // formal: no decision — Forward the exact pool and permit keys.
    async fn settle_mutation(&self, pool_id: &str, permit_id: &str) -> Result<bool, Self::Error> {
        Ok(self.pools.settle_mutation(pool_id, permit_id).await?)
    }

    // formal: no decision — Forward the pool key and preserve the decoded result.
    async fn mutation_permit(
        &self,
        pool_id: &str,
    ) -> Result<Option<PoolMutationPermit>, Self::Error> {
        Ok(self.pools.mutation_permit(pool_id).await?)
    }
}

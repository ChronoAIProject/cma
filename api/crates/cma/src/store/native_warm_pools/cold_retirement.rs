use super::MongoNativeWarmPools;
use crate::store::native_cold_pool_retirements::MongoColdPoolRetirements;

impl MongoNativeWarmPools {
    pub(crate) fn cold_pool_retirements(&self) -> MongoColdPoolRetirements {
        MongoColdPoolRetirements::open(&self.database, &self.deployment)
    }
}

//! Target insertion and lease acquisition.

use mongodb::{
    bson::{doc, DateTime, Document},
    options::ReturnDocument,
};

use super::{
    majority_collection, validate, MongoNativeWarmPools, PoolTarget, PoolTargetStore,
    WarmPoolError, COLLECTION,
};

impl MongoNativeWarmPools {
    pub(super) async fn insert_target(
        &self,
        target: PoolTarget,
        fenced: bool,
    ) -> Result<PoolTarget, WarmPoolError> {
        let mut row = mongodb::bson::serialize_to_document(&target)
            .map_err(|_| WarmPoolError::Unavailable)?;
        if fenced && target.binding.is_none() {
            row.insert("provider_create_never_dispatched", true);
        }
        let targets = majority_collection::<Document>(&self.database, COLLECTION);
        match targets.insert_one(row).await {
            Ok(_) => Ok(target),
            Err(_) => {
                // Includes a lost acknowledgement: the key remains authoritative.
                let mut filter = self.scope();
                filter.insert("plan.config_sha256", &target.plan.config_sha256);
                if self.held_plan(filter.clone()).await? {
                    return Err(WarmPoolError::Conflict);
                }
                if let Some(existing) = self.find(&target.id).await? {
                    return Ok(existing);
                }
                if self
                    .targets
                    .find_one(filter)
                    .await
                    .map_err(|_| WarmPoolError::Unavailable)?
                    .is_some()
                {
                    Err(WarmPoolError::Conflict)
                } else {
                    Err(WarmPoolError::Unavailable)
                }
            }
        }
    }

    pub(super) async fn claim_matching(
        &self,
        id: Option<&str>,
        include_retiring: bool,
    ) -> Result<Option<PoolTarget>, WarmPoolError> {
        let now = DateTime::now();
        let mut filter = self.scope();
        filter.extend(
            doc! {"retired":{"$ne":true},"lease_until":{"$lte":now},"reconcile_after":{"$lte":now}},
        );
        if let Some(id) = id {
            filter.insert("_id", id);
        }
        if !include_retiring {
            filter.insert("retiring", doc! {"$ne":true});
        }
        self.targets.find_one_and_update(filter, doc! {"$set":{
            "lease":uuid::Uuid::new_v4().to_string(),"lease_until":DateTime::from_millis(now.timestamp_millis()+60_000)}})
            .sort(doc! {"reconcile_after":1,"_id":1}).return_document(ReturnDocument::After)
            .await.map_err(|_| WarmPoolError::Unavailable)?.map(validate).transpose()
    }
}

//! Majority-acknowledged pool plans, original UIDs and desired capacity.
use async_trait::async_trait;
use futures_util::TryStreamExt;
use layer1_public::rest::admin::warm_pools::{ResizeWarmPoolBody, WarmPoolError};
use layer2_core::StoreError;
use layer3_adapter::agent_sandbox::{NativePoolBinding, NativePoolConfiguration};
use mongodb::{
    bson::{doc, DateTime, Document},
    options::{IndexOptions, ReturnDocument},
    Collection, Database, IndexModel,
};

use super::durability::majority_collection;
use crate::warm_pools::{
    OperatorReplicas, PoolFailure, PoolTarget, PoolTargetStore, RetirementScan,
};

pub(super) const COLLECTION: &str = "native_warm_pool_targets";
mod activation;
mod cold_retirement;
mod create_cutover;
mod failure;
mod fixed_prewarm;
mod released;
mod retirement;
#[cfg(test)]
pub(crate) use retirement::eligibility_tests::quarantined_retirement_fixture;
mod schema;
#[cfg(test)]
mod startup_containment_tests;
mod target_store;
pub(super) mod target_writes;

const MAX_TARGETS: i64 = 1000;

#[derive(Clone)]
pub(crate) struct MongoNativeWarmPools {
    targets: Collection<PoolTarget>,
    deployment: String,
    database: Database,
    admission: Option<std::sync::Arc<super::native_pool_admission::MongoNativePoolAdmission>>,
    startup_schema_verified: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    pub(super) startup_document_containment: bool,
    pub(super) released_lanes: Option<super::released_runtimes::MongoReleasedRuntimes>,
}

impl MongoNativeWarmPools {
    pub async fn open(database: &Database, deployment: &str) -> Result<Self, StoreError> {
        Self::prepare_schema(database).await?;
        Self::verify_schema(database).await?;
        Ok(Self::handles(database, deployment))
    }

    pub(super) async fn prepare_schema(database: &mongodb::Database) -> Result<(), StoreError> {
        crate::store::schema::ensure_collections(
            database,
            &[COLLECTION, crate::store::settings::SETTINGS],
        )
        .await?;
        let targets: mongodb::Collection<Document> = majority_collection(database, COLLECTION);
        let unique = IndexModel::builder()
            .keys(doc! {"plan.deployment":1,"plan.config_sha256":1})
            .options(IndexOptions::builder().unique(true).build())
            .build();
        crate::store::schema::startup_indexes(&targets, [unique])
            .await
            .map_err(|_| StoreError::Unavailable("create native pool identity index".into()))?;
        Ok(())
    }

    pub(super) async fn verify_schema(database: &Database) -> Result<(), StoreError> {
        schema::verify(database).await
    }

    pub(super) fn handles(database: &mongodb::Database, deployment: &str) -> Self {
        let targets = majority_collection(database, COLLECTION);
        Self {
            targets,
            deployment: deployment.into(),
            database: database.clone(),
            admission: None,
            startup_schema_verified: None,
            startup_document_containment: false,
            released_lanes: None,
        }
    }

    pub(super) fn require_startup_schema(mut self) -> Self {
        self.startup_schema_verified = Some(Default::default());
        self
    }

    pub(crate) async fn verify_startup_schema(&self) -> Result<(), StoreError> {
        Self::verify_schema(&self.database).await?;
        if let Some(verified) = &self.startup_schema_verified {
            verified.store(true, std::sync::atomic::Ordering::Release);
        }
        Ok(())
    }

    fn check_startup_schema(&self) -> Result<(), WarmPoolError> {
        if self
            .startup_schema_verified
            .as_ref()
            .is_some_and(|verified| !verified.load(std::sync::atomic::Ordering::Acquire))
        {
            return Err(WarmPoolError::Unavailable);
        }
        Ok(())
    }

    fn scope(&self) -> Document {
        doc! {"plan.deployment":&self.deployment, "document_schema_version":{"$in":[1_i64,2_i64]}}
    }

    async fn held_plan(&self, filter: Document) -> Result<bool, WarmPoolError> {
        if !self.startup_document_containment {
            return Ok(false);
        }
        let row = self
            .targets
            .clone_with_type::<Document>()
            .find_one(filter)
            .await
            .map_err(|_| WarmPoolError::Unavailable)?;
        Ok(row.as_ref().is_some_and(|row| {
            if decode_target(row).is_ok() {
                return false;
            }
            super::schema::log_held_document(COLLECTION, row.get("_id"));
            true
        }))
    }

    async fn check_fenced_write(
        &self,
        result: mongodb::error::Result<mongodb::results::UpdateResult>,
    ) -> Result<(), WarmPoolError> {
        let result = result.map_err(|_| WarmPoolError::Unavailable)?;
        if result.matched_count == 1 {
            Ok(())
        } else {
            Err(WarmPoolError::Conflict)
        }
    }
}

fn fence(target: &PoolTarget) -> Document {
    doc! {"_id":&target.id,"revision":target.revision,"lease":target.lease.clone(),
    "lease_until":{"$gt":DateTime::now()},"plan.deployment":&target.plan.deployment,
    "document_schema_version":target.document_schema_version,"retired":{"$ne":true}}
}

fn decode_target(row: &Document) -> Result<PoolTarget, WarmPoolError> {
    mongodb::bson::deserialize_from_document(row.clone())
        .map_err(|_| WarmPoolError::Unavailable)
        .and_then(validate)
}

fn validate(target: PoolTarget) -> Result<PoolTarget, WarmPoolError> {
    if target.document_schema_version != if target.machine { 2 } else { 1 }
        || target.revision < 1
        || target.applied_revision < 0
        || target.applied_revision > target.revision
        || (target.agent_plan_activated_at.is_some()
            && (target.machine || target.activated_at.is_none()))
        || (target.machine_plan_activated_at.is_some()
            && (!target.machine || target.activated_at.is_none()))
        || (target.retired && !target.retiring)
        || (target.retiring && target.target_replicas != 0)
        || target.target_replicas > 1000
        || target
            .operator_replicas
            .is_some_and(|choice| choice.replicas > 1000)
        || target.plan.spec.validate().is_err()
        || target.binding.as_ref().is_some_and(|binding| {
            binding.spec != target.plan.spec
                || binding.pod_policy != target.plan.pod_policy
                || binding.config_sha256 != target.plan.config_sha256
        })
    {
        return Err(WarmPoolError::Unavailable);
    }
    Ok(target)
}

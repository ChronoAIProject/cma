//! Target insertion and lease acquisition.

use futures_util::TryStreamExt;
use layer1_public::rest::admin::warm_pools::ResizeWarmPoolBody;
use layer3_adapter::agent_sandbox::{NativePoolBinding, NativePoolConfiguration};
use mongodb::{
    bson::{doc, DateTime, Document},
    options::{ReadConcern, ReturnDocument, WriteConcern},
    ClientSession, Collection,
};
use std::sync::Arc;

use super::{
    decode_target, validate, MongoNativeWarmPools, PoolTarget, PoolTargetStore, WarmPoolError,
    COLLECTION, MAX_TARGETS,
};

use crate::store::native_pool_admission::{self, MongoNativePoolAdmission};
use crate::store::sandbox_mongo::is_transient;
use crate::store::{commit_transaction, transaction_terminal::GuardedTerminal as _, CommitOutcome};

pub(in crate::store) fn exact_cold_target(
    deployment: &str,
    binding: &NativePoolBinding,
) -> Document {
    doc! {"plan.deployment":deployment, "$or":[
        {"plan.config_sha256":&binding.config_sha256},
        {"binding.uid":&binding.uid},
        {"binding.template_uid":&binding.template_uid},
    ]}
}

impl MongoNativeWarmPools {
    pub(crate) fn with_admission(
        mut self: Arc<Self>,
        admission: Option<Arc<MongoNativePoolAdmission>>,
    ) -> Arc<Self> {
        if admission.is_some() {
            Arc::make_mut(&mut self).admission = admission;
        }
        self
    }

    pub(super) async fn fence_target_publication(
        &self,
        plan: &NativePoolConfiguration,
        session: &mut ClientSession,
    ) -> Result<(), WarmPoolError> {
        if let Some(admission) = &self.admission {
            admission
                .fence_target_publication(&plan.config_sha256, session)
                .await
                .map_err(|_| WarmPoolError::Unavailable)?;
        }
        Ok(())
    }

    async fn insert_target_row(
        &self,
        target: &PoolTarget,
        row: Document,
    ) -> Result<(), WarmPoolError> {
        let rows = self.targets.clone_with_type::<Document>();
        let Some(admission) = &self.admission else {
            return rows
                .insert_one(row)
                .await
                .map(|_| ())
                .map_err(|_| WarmPoolError::Unavailable);
        };
        let mut session = admission
            .session()
            .await
            .map_err(|_| WarmPoolError::Unavailable)?;
        let outcome = async {
            admission
                .fence_target_publication(&target.plan.config_sha256, &mut session)
                .await?;
            rows.insert_one(row)
                .session(&mut session)
                .await
                .map_err(|_| {
                    layer3_adapter::AdapterError::Unavailable(
                        "native pool target could not be recorded".into(),
                    )
                })?;
            Ok(())
        }
        .await;
        native_pool_admission::finish(&mut session, outcome)
            .await
            .map_err(|_| WarmPoolError::Unavailable)
    }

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
        match self.insert_target_row(&target, row).await {
            Ok(()) => Ok(target),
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
        filter.insert(
            "$expr",
            doc! {"$and": [
                {"$in": [{"$type": "$lease_fence"}, ["missing", "int", "long"]]},
                {"$lt": [{"$ifNull": ["$lease_fence", 0_i64]}, i64::MAX]},
                {"$gte": [{"$ifNull": ["$lease_fence", 0_i64]}, 0_i64]},
            ]},
        );
        if let Some(id) = id {
            filter.insert("_id", id);
        }
        if !include_retiring {
            filter.insert("retiring", doc! {"$ne":true});
        }
        let lease_until = DateTime::from_millis(now.timestamp_millis() + 60_000);
        // Match existing writers on the string lease. Derive it from the
        // target revision and a counter advanced by the claim itself.
        let update = vec![
            doc! {"$set": {"lease_fence": {"$add": [{"$ifNull": ["$lease_fence", 0_i64]}, 1_i64]}}},
            doc! {"$set": {
                "lease": {"$concat": ["target:", {"$toString": "$revision"}, ":", {"$toString": "$lease_fence"}]},
                "lease_until": lease_until,
            }},
        ];
        if self.startup_document_containment {
            return self.claim_decodable(filter, &update).await;
        }
        self.targets
            .find_one_and_update(filter, update)
            .sort(doc! {"reconcile_after":1,"_id":1})
            .return_document(ReturnDocument::After)
            .await
            .map_err(|_| WarmPoolError::Unavailable)?
            .map(validate)
            .transpose()
    }

    async fn claim_decodable(
        &self,
        filter: Document,
        update: &[Document],
    ) -> Result<Option<PoolTarget>, WarmPoolError> {
        let rows = self.targets.clone_with_type::<Document>();
        let mut due = rows
            .find(filter.clone())
            .sort(doc! {"reconcile_after":1,"_id":1})
            .limit(MAX_TARGETS + 1)
            .await
            .map_err(|_| WarmPoolError::Unavailable)?;
        let mut scanned = 0;
        while let Some(row) = due
            .try_next()
            .await
            .map_err(|_| WarmPoolError::Unavailable)?
        {
            scanned += 1;
            if scanned > MAX_TARGETS {
                return Err(WarmPoolError::Unavailable);
            }
            let Ok(target) = decode_target(&row) else {
                crate::store::schema::log_held_document(COLLECTION, row.get("_id"));
                continue;
            };
            let mut exact = filter.clone();
            exact.insert("_id", &target.id);
            if let Some(claimed) = claim_inspected(&rows, exact, &row, update).await? {
                return decode_target(&claimed).map(Some);
            }
        }
        Ok(None)
    }
}

/// Compare the inspected BSON inside the transaction, then let Mongo fence
/// the write against edits that did not advance the application revision.
async fn claim_inspected(
    rows: &Collection<Document>,
    exact: Document,
    inspected: &Document,
    update: &[Document],
) -> Result<Option<Document>, WarmPoolError> {
    let mut session = rows
        .client()
        .start_session()
        .await
        .map_err(|_| WarmPoolError::Unavailable)?;
    session
        .start_transaction()
        .read_concern(ReadConcern::snapshot())
        .write_concern(WriteConcern::majority())
        .await
        .map_err(|_| WarmPoolError::Unavailable)?;
    let result: mongodb::error::Result<Option<Document>> = async {
        let current = rows.find_one(exact.clone()).session(&mut session).await?;
        if current.as_ref() != Some(inspected) {
            return Ok(None);
        }
        rows.find_one_and_update(exact, update.to_vec())
            .return_document(ReturnDocument::After)
            .session(&mut session)
            .await
    }
    .await;
    match result {
        Ok(Some(claimed)) => match commit_transaction(&mut session).await {
            CommitOutcome::Committed => Ok(Some(claimed)),
            CommitOutcome::Retry(_) => Ok(None),
            CommitOutcome::Unknown(_) | CommitOutcome::Failed(_) => Err(WarmPoolError::Unavailable),
        },
        other => {
            session
                .abort_guarded()
                .await
                .map_err(|_| WarmPoolError::Unavailable)?;
            match other {
                Ok(_) => Ok(None),
                Err(error) if is_transient(&error) => Ok(None),
                _ => Err(WarmPoolError::Unavailable),
            }
        }
    }
}

impl MongoNativeWarmPools {
    pub(super) async fn bind_target(
        &self,
        target: &PoolTarget,
        binding: &NativePoolBinding,
    ) -> Result<(), WarmPoolError> {
        if binding.spec != target.plan.spec
            || binding.pod_policy != target.plan.pod_policy
            || binding.config_sha256 != target.plan.config_sha256
        {
            return Err(WarmPoolError::Conflict);
        }
        let mut filter = super::fence(target);
        filter.insert("binding", mongodb::bson::Bson::Null);
        let value =
            mongodb::bson::serialize_to_bson(binding).map_err(|_| WarmPoolError::Unavailable)?;
        self.check_fenced_write(
            self.targets
                .update_one(filter, doc! {"$set":{"binding":value}})
                .await,
        )
        .await
    }

    pub(super) async fn resize_target(
        &self,
        id: &str,
        body: &ResizeWarmPoolBody,
        operator_choice: bool,
    ) -> Result<PoolTarget, WarmPoolError> {
        let mut filter = self.scope();
        filter.extend(doc! {
            "_id": id,
            "revision": body.expected_revision as i64,
            "retiring": {"$ne": true},
            "retired": {"$ne": true},
            "lease_until": {"$lte": DateTime::now()},
        });
        let mut fields = doc! {
            "target_replicas": i64::from(body.target_replicas),
            "error": mongodb::bson::Bson::Null,
            "reconciliation_failure": mongodb::bson::Bson::Null,
            "reconcile_after": DateTime::from_millis(0),
        };
        if operator_choice {
            // Same fenced write as the count, so the decision is never ahead of it.
            filter.insert("machine", true);
            fields.insert(
                "operator_replicas",
                doc! {"replicas": i64::from(body.target_replicas), "at": DateTime::now()},
            );
        }
        let revision = body.expected_revision as i64 + 1;
        fields.insert("revision", revision);
        fields.insert(
            "operator_resize",
            doc! {"$cond": [
                {"$eq": [{"$type": "$binding"}, "object"]},
                {"revision": revision, "pool_uid": "$binding.uid", "template_uid": "$binding.template_uid"},
                mongodb::bson::Bson::Null,
            ]},
        );
        let update = vec![doc! {"$set": fields}];
        let updated = self
            .targets
            .find_one_and_update(filter, update)
            .return_document(ReturnDocument::After)
            .await
            .map_err(|_| WarmPoolError::Unavailable)?;
        match updated {
            Some(target) => validate(target),
            None => {
                if self.find(id).await?.is_none() {
                    Err(WarmPoolError::NotFound)
                } else {
                    Err(WarmPoolError::Conflict)
                }
            }
        }
    }

    pub(super) async fn request_reconcile_target(
        &self,
        id: &str,
        expected_revision: u64,
    ) -> Result<PoolTarget, WarmPoolError> {
        let now = DateTime::now();
        let now_ms = now.timestamp_millis();
        let mut filter = self.scope();
        filter.extend(doc! {
            "_id": id,
            "revision": expected_revision as i64,
            "retired": {"$ne": true},
            "lease_until": {"$lte": now},
        });
        let update = vec![doc! {
            "$set": {
                "reconcile_after": DateTime::from_millis(0),
                "reconciliation_failure": {
                    "$cond": [
                        {"$eq": [{"$type": "$reconciliation_failure"}, "object"]},
                        {"$mergeObjects": ["$reconciliation_failure", {"retry_after_ms": now_ms}]},
                        "$reconciliation_failure",
                    ]
                },
            }
        }];
        let updated = self
            .targets
            .find_one_and_update(filter, update)
            .return_document(ReturnDocument::After)
            .await
            .map_err(|_| WarmPoolError::Unavailable)?;
        match updated {
            Some(target) => validate(target),
            None => {
                if self.find(id).await?.is_none() {
                    Err(WarmPoolError::NotFound)
                } else {
                    Err(WarmPoolError::Conflict)
                }
            }
        }
    }
}

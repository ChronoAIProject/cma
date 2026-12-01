use layer2_core::sandbox::{SandboxStoreError, WarmSandbox};
use mongodb::bson::{doc, Document};
use mongodb::options::ReturnDocument;

use super::{document, read, unavailable};
use crate::store::sandbox_mongo::{signed, MongoSandboxStore};

pub(crate) struct WarmSandboxClaim {
    pub record: WarmSandbox,
    token: Document,
}

impl MongoSandboxStore {
    pub(crate) async fn claim_legacy_warm_cleanup(
        &self,
        at: &str,
        until: &str,
    ) -> Result<Option<WarmSandboxClaim>, SandboxStoreError> {
        self.claim_warm_work(at, until, &["retiring"]).await
    }

    #[cfg(test)]
    pub(crate) async fn claim_warmup_work(
        &self,
        at: &str,
        until: &str,
    ) -> Result<Option<WarmSandboxClaim>, SandboxStoreError> {
        self.claim_warm_work(at, until, &["preparing", "installing", "ready", "retiring"])
            .await
    }

    async fn claim_warm_work(
        &self,
        at: &str,
        until: &str,
        states: &[&str],
    ) -> Result<Option<WarmSandboxClaim>, SandboxStoreError> {
        if layer2_core::seconds_from_rfc3339(at).is_none()
            || layer2_core::seconds_from_rfc3339(until).is_none()
            || until <= at
        {
            return Err(SandboxStoreError::Conflict);
        }
        let document = self
            .warm_sandboxes
            .find_one_and_update(
                doc! {
                    "state": { "$in": states },
                    "lease_until": { "$lte": at }, "check_after": { "$lte": at },
                    "$expr":{"$and":[
                        {"$lte":["$lease_until",server_now()]},
                        {"$lte":["$check_after",server_now()]},
                        {"$gt":[{"$literal":until},server_now()]},
                        {"$or":[
                            {"$in":[{"$type":"$lease_token"},["missing","null","string"]]},
                            {"$and":[
                                {"$eq":[{"$type":"$lease_token"},"object"]},
                                {"$eq":[{"$type":"$lease_token.holder"},"string"]},
                                {"$eq":[{"$type":"$lease_token.fence"},"long"]},
                                {"$gte":["$lease_token.fence",1_i64]},
                                {"$lt":["$lease_token.fence",i64::MAX]},
                            ]},
                        ]},
                    ]},
                },
                vec![doc! {"$set":{
                    "lease_token":{
                        "holder": {"$literal": format!("legacy-warm-worker:{}", std::process::id())},
                        "fence": {"$add":[{"$ifNull":["$lease_token.fence",0_i64]},1_i64]},
                    },
                    "lease_until": {"$literal":until},
                }}],
            )
            .sort(doc! { "check_after": 1, "_id": 1 })
            .return_document(ReturnDocument::After)
            .await
            .map_err(unavailable)?;
        document
            .as_ref()
            .map(|value| {
                Ok(WarmSandboxClaim {
                    record: read(value)?,
                    token: value
                        .get_document("lease_token")
                        .map_err(|_| SandboxStoreError::Conflict)?
                        .clone(),
                })
            })
            .transpose()
    }

    pub(crate) async fn renew_warmup_work(
        &self,
        claim: &WarmSandboxClaim,
        until: &str,
    ) -> Result<(), SandboxStoreError> {
        if layer2_core::seconds_from_rfc3339(until).is_none() {
            return Err(SandboxStoreError::Conflict);
        }
        let mut filter = claim_filter(claim)?;
        filter.insert(
            "$and",
            vec![doc! {"$expr":{"$gt":[{"$literal":until},server_now()]}}],
        );
        let result = self
            .warm_sandboxes
            .update_one(filter, doc! { "$max": { "lease_until": until } })
            .await
            .map_err(unavailable)?;
        if result.matched_count != 1 {
            return Err(SandboxStoreError::Conflict);
        }
        Ok(())
    }

    pub(crate) async fn finish_warmup_work(
        &self,
        claim: &WarmSandboxClaim,
        mut next: WarmSandbox,
        at: &str,
        check_after: &str,
    ) -> Result<(), SandboxStoreError> {
        if next.id != claim.record.id
            || next.plan != claim.record.plan
            || next.created_at != claim.record.created_at
            || next.revision != claim.record.revision
        {
            return Err(SandboxStoreError::Conflict);
        }
        next.revision = next
            .revision
            .checked_add(1)
            .ok_or(SandboxStoreError::Conflict)?;
        next.updated_at = at.into();
        let mut value = document(&next)?;
        // Keep the counter on the idle row so the next claim cannot reuse it.
        value.insert("lease_token", claim.token.clone());
        value.insert("lease_until", at);
        value.insert("check_after", check_after);
        let mut filter = claim_filter(claim)?;
        filter.insert("lease_until", doc! {"$gt":at});
        let result = self
            .warm_sandboxes
            .replace_one(filter, value)
            .await
            .map_err(unavailable)?;
        if result.matched_count != 1 {
            return Err(SandboxStoreError::Conflict);
        }
        self.warmup_changed.notify_one();
        Ok(())
    }
}

fn claim_filter(claim: &WarmSandboxClaim) -> Result<mongodb::bson::Document, SandboxStoreError> {
    Ok(
        // Compare the whole token as a scalar. MongoDB query equality can match
        // an array element, which is not valid persisted cleanup custody.
        doc! { "_id": claim.record.id.as_str(),
            "$expr":{"$and":[
                {"$eq":["$lease_token",{"$literal": &claim.token}]},
                {"$gt":["$lease_until",server_now()]},
            ]},
            "revision": signed(claim.record.revision, "warm Sandbox revision").map_err(SandboxStoreError::Corrupt)?,
        },
    )
}

fn server_now() -> mongodb::bson::Document {
    doc! {"$dateToString":{"date":"$$NOW","format":"%Y-%m-%dT%H:%M:%SZ","timezone":"UTC"}}
}

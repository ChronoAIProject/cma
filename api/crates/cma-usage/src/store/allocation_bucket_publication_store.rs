//! Server-time lease claims and fenced allocation bucket publication.
use crate::{
    allocation_bucket_lease_rules::{
        allocation_bucket_claim, allocation_bucket_erasure, claim_clock, claim_generation,
        publication_add_bytes, publication_bytes, publication_commit_result, publication_count,
        publication_delay, publication_fence, publication_lease_filter, publication_owner_allowed,
        publication_replace, AllocationBucketErasure, PublicationCommit,
    },
    allocation_bucket_publication::check_bucket_schema_version,
    allocation_bucket_schema_plan::Lane,
    allocation_buckets::{DayBucket, COLLECTION},
    pool::DB_DEADLINE,
    sandbox_metrics::{MetricsError, Result},
    unavailable, ReportingStore, CONTROL,
};
use mongodb::{
    bson::{self, doc, Document},
    options::{ReturnDocument, WriteConcern},
    ClientSession,
};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, future::Future};

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Progress {
    pub day: u64,
    pub cutoff: u64,
    pub after: Option<String>,
    pub pass_complete: bool,
}

pub struct Lease {
    pub lane: Lane,
    pub holder: String,
    pub generation: i64,
    pub at: u64,
    pub progress: Option<Progress>,
}

impl Lease {
    // formal: core — Encode the proved control key, lease identity and strict server-time test as MongoDB BSON. | allocation_bucket_lease_rules::publication_lease_filter
    fn fence(&self) -> Document {
        let filter = publication_lease_filter(self.lane, &self.holder, self.generation);
        let mut active = Document::new();
        active.insert(
            filter.comparison,
            vec![filter.lease_until, filter.server_time],
        );
        doc! {"_id":filter.key,"holder":filter.holder,"generation":filter.generation,
        "$expr":active}
    }
}

pub trait AllocationBucketTransaction: Sync {
    fn start<'a>(
        &'a self,
        session: &'a mut ClientSession,
    ) -> impl Future<Output = Result<()>> + Send + 'a;
    fn commit<'a>(
        &'a self,
        session: &'a mut ClientSession,
    ) -> impl Future<Output = PublicationCommit> + Send + 'a;
    fn active_erasure<'a>(
        &'a self,
        query: AllocationBucketErasure<'a>,
        session: &'a mut ClientSession,
    ) -> impl Future<Output = Result<bool>> + Send + 'a;
}

// formal: core — Use the existing server-time lease with the proved signed clock and positive generation decisions. | allocation_bucket_lease_rules::claim_generation
pub async fn claim_allocation_buckets(store: &ReportingStore, lane: Lane) -> Result<Option<Lease>> {
    let holder = uuid::Uuid::new_v4().to_string();
    let plan = allocation_bucket_claim(lane);
    let mut due_lease = Document::new();
    due_lease.insert(plan.comparison, vec![plan.lease_until, plan.server_time]);
    let mut due_next = Document::new();
    due_next.insert(plan.comparison, vec![plan.next_at, plan.server_time]);
    let mut due = Document::new();
    due.insert(plan.conjunction, vec![due_lease, due_next]);
    let row = store
        .collection(CONTROL)
        .find_one_and_update(
            doc! {"_id":plan.key,"document_schema_version":plan.schema,
            "$expr":due},
            vec![doc! {"$set":{"holder":{"$literal":&holder},
            "generation":{"$add":["$generation",plan.generation_step]},
            "claimed_at":plan.server_time,
            "lease_until":{"$add":[plan.server_time,plan.lease_ms]}}}],
        )
        .return_document(ReturnDocument::After)
        .write_concern(WriteConcern::majority())
        .max_time(DB_DEADLINE)
        .await
        .map_err(unavailable)?;
    let Some(row) = row else {
        return Ok(None);
    };
    let millis = row
        .get_datetime("claimed_at")
        .map_err(unavailable)?
        .timestamp_millis();
    let at = claim_clock(millis)?;
    let progress = if let Some(progress) = row.get("record") {
        check_bucket_schema_version(row.get_i64("document_schema_version").ok())?;
        Some(bson::deserialize_from_bson(progress.clone()).map_err(unavailable)?)
    } else {
        None
    };
    let generation = claim_generation(row.get_i64("generation").ok())?;
    Ok(Some(Lease {
        lane,
        holder,
        generation,
        at,
        progress,
    }))
}

// formal: core — Apply the page and lease-fence rules on the original transaction and return its proved commit disposition. | allocation_bucket_lease_rules::publication_commit_result
pub async fn publish_allocation_buckets(
    store: &ReportingStore,
    transaction: &impl AllocationBucketTransaction,
    lease: &Lease,
    buckets: &[DayBucket],
    progress: &Progress,
) -> Result<()> {
    publication_count(buckets.len())?;
    let documents = buckets
        .iter()
        .map(DayBucket::document)
        .collect::<Result<Vec<_>>>()?;
    let bytes = documents.iter().try_fold(0, |sum, document| {
        bson::serialize_to_vec(document)
            .map(|encoded| publication_add_bytes(sum, encoded.len()))
            .map_err(unavailable)
    })?;
    publication_bytes(bytes)?;

    let mut session = store.client.start_session().await.map_err(unavailable)?;
    transaction.start(&mut session).await?;
    // Take the lease write before publishing any bucket from this page.
    let changed = store
        .collection(CONTROL)
        .update_one(lease.fence(), doc! {"$inc":{"publication_attempt":1_i64}})
        .session(&mut session)
        .await
        .map_err(unavailable)?
        .matched_count;
    publication_fence(changed)?;

    let mut checked_owners = HashMap::new();
    for (bucket, mut document) in buckets.iter().zip(documents) {
        if let Ok(owner) = document.get_str("owner") {
            let deleting = match checked_owners.get(owner).copied() {
                Some(deleting) => deleting,
                None => {
                    let deleting = transaction
                        .active_erasure(allocation_bucket_erasure(owner), &mut session)
                        .await?;
                    checked_owners.insert(owner.to_owned(), deleting);
                    deleting
                }
            };
            if !publication_owner_allowed(deleting) {
                continue;
            }
        }
        let existing = store
            .collection(COLLECTION)
            .find_one(doc! {"_id":bucket.key()})
            .session(&mut session)
            .await
            .map_err(unavailable)?;
        let prior = existing.as_ref().map(|existing| {
            let old = DayBucket::read(existing)?;
            old.may_replace(bucket, existing, &document)
        });
        if !publication_replace(prior)? {
            continue;
        }
        document.insert("publication_lane", lease.lane.key());
        document.insert("publication_generation", lease.generation);
        store
            .collection(COLLECTION)
            .replace_one(doc! {"_id":bucket.key()}, document)
            .upsert(true)
            .session(&mut session)
            .await
            .map_err(unavailable)?;
    }

    // Recheck the same lease after all writes and before committing the progress.
    let encoded = bson::serialize_to_bson(progress).map_err(unavailable)?;
    let changed = store
        .collection(CONTROL)
        .update_one(
            lease.fence(),
            vec![doc! {
                "$set":{"record":{"$literal":encoded},"lease_until":"$$NOW",
                    "next_at":{"$add":["$$NOW",publication_delay(progress.pass_complete)]}}
            }],
        )
        .session(&mut session)
        .await
        .map_err(unavailable)?
        .matched_count;
    publication_fence(changed)?;
    publication_commit_result(transaction.commit(&mut session).await)
}

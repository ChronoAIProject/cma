//! Exact report retirement writes and bounded cleanup receipts.

use super::{control::server_seconds, *};
use crate::report_retirement_rules::{
    report_cleanup_deadline, report_retired_state, report_sweep_limit, report_sweep_receipt,
};
use crate::{pool::DB_DEADLINE, transaction_scope as tx, ReportingStore};
use mongodb::{bson::Bson, ClientSession};

pub use crate::report_retirement_rules::{
    report_retirement_fenced, report_sweep_batch, report_sweep_order, ChildFamily, SweepBatch,
};

pub use crate::report_snapshot::VIEW_KIND;

// Today's row must still match the candidate's generation and projection.
// formal: no decision — Carry typed driver getters and preserve raw BSON values, distinguishing absent fields from stored null.
pub fn retirement_fence(job: &Document) -> Result<Document> {
    Ok(doc! {
        "_id":job.get_str("_id").map_err(unavailable)?,
        "state":job.get_str("state").map_err(unavailable)?,
        "reserved":true,
        "generation":job.get_i64("generation").map_err(unavailable)?,
        "kind":job.get("kind").cloned().unwrap_or_else(|| doc! {"$exists":false}.into()),
        GENERATION_FIELD:job.get(GENERATION_FIELD).cloned().unwrap_or_else(|| doc! {"$exists":false}.into()),
    })
}

// formal: core — BSON supplies the kind to report_retired_state, which selects the exact state. | crate::report_retirement_rules::report_retired_state
pub fn retired_state(job: &Document) -> &'static str {
    let kind = job.get("kind").map(Bson::as_str);
    report_retired_state(crate::report_snapshot::report_snapshot_kind(kind))
}

// formal: core — BSON carries the candidate fence and server-time expiry. report_retired_state selects the terminal state. | crate::report_retirement_rules::report_retired_state
pub fn retirement_write(job: &Document) -> Result<(Document, Vec<Document>)> {
    let mut filter = retirement_fence(job)?;
    filter.insert(
        "$expr",
        doc! {"$or":[
            {"$lte":["$logical_expires_at",server_seconds()]},
            {"$and":[{"$eq":["$kind",VIEW_KIND]},
                {"$lte":[{"$ifNull":["$retire_after",i64::MAX]},server_seconds()]}]},
        ]},
    );
    let update = vec![doc! {"$set":{
        "state":retired_state(job),"expires_at":Bson::Null,"cleanup_at":"$$NOW",
    }}];
    Ok((filter, update))
}

// formal: core — Read the MongoDB deletion receipt and apply the exact report_sweep_receipt rule. | crate::report_retirement_rules::report_sweep_receipt
pub fn sweep_succeeded(reply: &Document, expected: i64) -> bool {
    report_sweep_receipt(
        reply
            .get_array("writeErrors")
            .is_ok_and(|errors| !errors.is_empty()),
        reply.contains_key("writeConcernError"),
        reply
            .get_i64("n")
            .or_else(|_| reply.get_i32("n").map(i64::from))
            .ok(),
        expected,
    )
}

pub const SLOT: &str = "report_cleanup";
const SWEEP_SECONDS: u64 = 30;
const CHILD_BATCH: u8 = 64;

impl ReportingStore {
    // formal: core — MongoDB supplies available work and lease ownership before the proved report sweep. | crate::report_retirement_rules::report_sweep_order
    pub async fn prune_cache(&self, at: u64, projection_collection: &str) -> Result<()> {
        let has_work = self
            .collection(JOBS)
            .find_one(doc! {"reserved":true,"$or":[
                {"expires_at":{"$type":"date"}},
                {"logical_expires_at":{"$lte":at as i64}},
                {"kind":VIEW_KIND,"retire_after":{"$lte":at as i64}},
            ]})
            .projection(doc! {"_id": 1})
            .max_time(DB_DEADLINE)
            .await
            .map_err(unavailable)?
            .is_some();
        if !has_work {
            return Ok(());
        }
        let holder = uuid::Uuid::new_v4().simple().to_string();
        if !self.lease(SLOT, &holder, SWEEP_SECONDS).await? {
            return Ok(());
        }
        // On failure every replica waits out this lease before retrying.
        self.prune_one(at, &holder, projection_collection).await?;
        self.release(SLOT, &holder).await
    }

    // formal: core — MongoDB reads, its session and lease compose the proved cleanup order and receipt rules. | crate::report_retirement_rules::report_sweep_order
    async fn prune_one(&self, at: u64, holder: &str, projection_collection: &str) -> Result<()> {
        // Disarm the earliest legacy TTL before selecting a reserved parent.
        self.collection(JOBS)
            .find_one_and_update(
                doc! {"reserved":true,"expires_at":{"$type":"date"}},
                doc! {"$set":{"expires_at":Bson::Null}},
            )
            .sort(doc! {"expires_at":1})
            .projection(doc! {"_id":1})
            .max_time(DB_DEADLINE)
            .await
            .map_err(unavailable)?;

        let Some(job) = self
            .collection(JOBS)
            .find_one(doc! {"reserved":true,"$or":[
                {"logical_expires_at":{"$lte":at as i64}},
                {"kind":VIEW_KIND,"retire_after":{"$lte":at as i64}},
            ]})
            .sort(doc! {"cleanup_at":1,"_id":1})
            .projection(doc! {"_id":1,"kind":1,"state":1,"generation":1,GENERATION_FIELD:1})
            .max_time(DB_DEADLINE)
            .await
            .map_err(unavailable)?
        else {
            return Ok(());
        };
        if !self.retire_expired_report(&job).await? {
            return Ok(());
        }
        let mut fence = retirement_fence(&job)?;
        fence.insert("state", retired_state(&job));
        let id = job.get_str("_id").map_err(unavailable)?;
        let order = report_sweep_order(job.contains_key(GENERATION_FIELD));
        tx::run(
            &self.client,
            (self, &fence, id, holder, &order, projection_collection),
            |&(store, fence, id, holder, order, projection_collection), session| {
                Box::pin(async move {
                    store.fence_control_transaction(SLOT, holder, session).await?;
                    let touched = store
                        .collection(JOBS)
                        .update_one(fence.clone(), doc! {"$inc":{"cleanup_revision":1_i64}})
                        .session(&mut *session)
                        .await
                        .map_err(tx::mongo)?;
                    if !report_retirement_fenced(touched.matched_count) {
                        return Ok(());
                    }

                    let mut remaining = CHILD_BATCH;
                    for family in order.iter().flatten() {
                        let (collection, filter) = match family {
                            ChildFamily::Rows => (ROWS, doc! {"report_id":id}),
                            ChildFamily::Charts => (CHARTS, doc! {"report_id":id}),
                            ChildFamily::Derived => (projection_collection, doc! {"report_id":id,"kind":{"$ne":"contributor"}}),
                            ChildFamily::Contributors => (projection_collection, doc! {"report_id":id,"kind":"contributor"}),
                        };
                        if !store.sweep_children(collection, filter, &mut remaining, session).await? {
                            return Ok(());
                        }
                    }
                    let expires_at = match report_cleanup_deadline(at) {
                        Some(cutoff) => cutoff,
                        None => at + 60,
                    };
                    store.collection(JOBS).update_one(
                        fence.clone(),
                        doc! {"$set":{"reserved":false,"bytes":0_i64,"expires_at":expires(expires_at)}},
                    ).session(session).await.map_err(tx::mongo)?;
                    Ok(())
                })
            },
            self.transaction_policy,
        ).await
    }

    // formal: core — MongoDB BSON supplies candidate IDs and the delete acknowledgement for the proved bounded sweep. | crate::report_retirement_rules::report_sweep_batch
    async fn sweep_children(
        &self,
        collection: &str,
        filter: Document,
        remaining: &mut u8,
        session: &mut ClientSession,
    ) -> tx::Result<bool> {
        let mut cursor = self
            .collection(collection)
            .find(filter.clone())
            .projection(doc! {"_id":1})
            .limit(report_sweep_limit(*remaining))
            .max_time(DB_DEADLINE)
            .session(&mut *session)
            .await
            .map_err(tx::mongo)?;
        let mut ids = Vec::new();
        while let Some(child) = cursor
            .next(&mut *session)
            .await
            .transpose()
            .map_err(tx::mongo)?
        {
            ids.push(
                child
                    .get("_id")
                    .cloned()
                    .ok_or_else(|| tx::domain(MetricsError::Unavailable))?,
            );
        }
        let plan = report_sweep_batch(ids.len(), *remaining);
        ids.truncate(plan.count);
        if !ids.is_empty() {
            let mut exact = filter;
            exact.insert("_id", doc! {"$in":ids});
            let reply = self.db
                .run_command(doc! {"delete":collection,"deletes":[{"q":exact,"limit":0}],"maxTimeMS":2000_i64})
                .session(&mut *session)
                .await
                .map_err(tx::mongo)?;
            if !sweep_succeeded(&reply, plan.count as i64) {
                return Err(tx::domain(MetricsError::Unavailable));
            }
        }
        *remaining = plan.remaining;
        Ok(plan.exhausted)
    }

    // formal: core — MongoDB checks the original fence and server-side deadline, then the proved rule checks its matched count. | crate::report_retirement_rules::report_retirement_fenced
    pub async fn retire_expired_report(&self, candidate: &Document) -> Result<bool> {
        let (filter, update) = retirement_write(candidate)?;
        let updated = self
            .collection(JOBS)
            .update_one(filter, update)
            .await
            .map_err(unavailable)?;
        Ok(report_retirement_fenced(updated.matched_count))
    }
}

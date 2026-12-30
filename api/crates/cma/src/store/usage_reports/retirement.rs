use super::*;
use cma_usage::report_retirement::{
    report_retirement_fenced, report_sweep_batch, report_sweep_order, retired_state,
    retirement_fence, retirement_write, sweep_succeeded, ChildFamily,
};
use mongodb::{bson::Bson, ClientSession};

pub(super) const SLOT: &str = "report_cleanup";
const SWEEP_SECONDS: u64 = 30;
const CHILD_BATCH: u8 = 64;

impl ReportingStore {
    pub(crate) async fn prune_cache(&self, at: u64) -> Result<()> {
        self.check_circuit(at)?;
        let has_work = self
            .collection(JOBS)
            .find_one(doc! {"reserved":true,"$or":[
                {"expires_at":{"$type":"date"}},
                {"logical_expires_at":{"$lte":at as i64}},
                {"kind":views::VIEW_KIND,"retire_after":{"$lte":at as i64}},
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
        self.prune_one(at, &holder).await?;
        self.release(SLOT, &holder).await
    }

    // formal: blocked — MongoDB applies the exact parent fence in a session. report_sweep_order and report_sweep_batch govern child deletion. | report_retirement::retirement_keeps_exact_parent_and_delete_receipt
    async fn prune_one(&self, at: u64, holder: &str) -> Result<()> {
        // Older binaries armed a delayed TTL on reserved unprojected parents.
        // Disarm the earliest such parent as part of each bounded maintenance tick.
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
                {"kind":views::VIEW_KIND,"retire_after":{"$lte":at as i64}},
            ]})
            .sort(doc! {"cleanup_at":1,"_id":1})
            .projection(doc! {"_id":1,"kind":1,"state":1,"generation":1,
            aggregate_projections::GENERATION_FIELD:1})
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
        let projected = job.contains_key(aggregate_projections::GENERATION_FIELD);
        tx::run(
            &self.client,
            (self, &fence, id, holder),
            |&(store, fence, id, holder), session| {
                Box::pin(async move {
                    store
                        .fence_control_transaction(SLOT, holder, session)
                        .await?;
                    // Conflicts with any concurrent update to this exact parent.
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
                    for family in report_sweep_order(projected).into_iter().flatten() {
                        let (collection, filter) = match family {
                            ChildFamily::Rows => (ROWS, doc! {"report_id":id}),
                            ChildFamily::Charts => (CHARTS, doc! {"report_id":id}),
                            ChildFamily::Derived => (
                                aggregate_projections::COLLECTION,
                                doc! {"report_id":id,"kind":{"$ne":"contributor"}},
                            ),
                            ChildFamily::Contributors => (
                                aggregate_projections::COLLECTION,
                                doc! {"report_id":id,"kind":"contributor"},
                            ),
                        };
                        if !store
                            .sweep_children(collection, filter, &mut remaining, session)
                            .await?
                        {
                            return Ok(());
                        }
                    }
                    store
                        .collection(JOBS)
                        .update_one(
                            fence.clone(),
                            doc! {"$set":{
                                "reserved":false,"bytes":0_i64,"expires_at":expires(at + 60),
                            }},
                        )
                        .session(session)
                        .await
                        .map_err(tx::mongo)?;
                    Ok(())
                })
            },
        )
        .await
    }

    // formal: blocked — MongoDB cursor and command supply the children and write receipt. report_sweep_batch and report_sweep_receipt govern progress. | report_retirement::retirement_keeps_exact_parent_and_delete_receipt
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
            .limit(i64::from(*remaining) + 1)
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
        let batch = report_sweep_batch(ids.len(), *remaining);
        ids.truncate(batch.count);
        if !ids.is_empty() {
            let mut exact = filter;
            exact.insert("_id", doc! {"$in":ids});
            let reply = self.db
                .run_command(doc! {"delete":collection,"deletes":[{"q":exact,"limit":0}],"maxTimeMS":2000_i64})
                .session(&mut *session)
                .await
                .map_err(tx::mongo)?;
            if !sweep_succeeded(&reply, batch.count as i64) {
                return Err(tx::domain(MetricsError::Unavailable));
            }
            *remaining = batch.remaining;
        }
        Ok(batch.exhausted)
    }

    // formal: blocked — MongoDB evaluates the two deadlines under the retained parent fence. report_retired_state selects the stored terminal state. | report_retirement::retirement_keeps_exact_parent_and_delete_receipt
    pub(super) async fn retire_expired_report(&self, candidate: &Document) -> Result<bool> {
        // An indexed selection supplies candidates only. Match the actual
        // generation, state, projection and server-time deadline before retiring.
        let (filter, update) = retirement_write(candidate)?;
        let updated = self
            .collection(JOBS)
            .update_one(filter, update)
            .await
            .map_err(unavailable)?;
        Ok(report_retirement_fenced(updated.matched_count))
    }
}

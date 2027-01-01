//! Report job claim, generation-fenced rows and terminal publication.

use super::usage_reports::{
    decode, encode, expires, now, unavailable, ReportNotifications, ViewFinishRequest, CHARTS,
    GENERATION_FIELD, JOBS, MANIFEST_FIELD, ROWS,
};
use crate::{
    pool::DB_DEADLINE,
    report_lifecycle::fallback_sort_key,
    report_snapshot::{report_snapshot_kind, SnapshotKind, VIEW_KIND},
    report_view_finish_rules::view_finish_ack,
    report_work_rules::{
        report_chunk_add, report_chunk_admitted, report_chunk_writes, report_claim_cleanup,
        report_claim_fence, report_claim_plan, report_finish_plan, report_pressure_deferral,
        report_row_sort_plan, report_row_storage, ReportClaimPlan, ReportCleanupFamily,
        ReportSortFields, ReportSortValue,
    },
    sandbox_metrics::{
        MetricsError, Report, Result, Row, FINALIZATION_DELAY_SECONDS, REPORT_TTL_SECONDS,
    },
    transaction_scope as tx, ReportingStore,
};
use mongodb::{
    bson::{doc, Bson, Document},
    options::ReturnDocument,
};

#[derive(Clone)]
pub struct ViewLease {
    pub key: String,
    pub revision: i64,
}

pub struct ReportLease {
    pub report: Report,
    pub holder: String,
    pub generation: i64,
    pub slot: String,
    pub view: Option<ViewLease>,
}
// formal: core — Render the proved candidate states and time comparisons as BSON. | crate::report_work_rules::report_claim_plan
pub fn report_claim_filter(at: u64) -> (ReportClaimPlan, Document) {
    let plan = report_claim_plan(at);
    let comparison = |operator| {
        let mut document = Document::new();
        document.insert(operator, plan.expires_after);
        document
    };
    let candidates = plan
        .candidates
        .iter()
        .map(|candidate| {
            let mut filter = Document::new();
            if candidate.retained {
                filter.insert("kind", VIEW_KIND);
            }
            filter.insert("state", candidate.state);
            if candidate.expired_lease {
                filter.insert("lease_until", comparison(plan.lease_operator));
            }
            filter
        })
        .collect::<Vec<_>>();
    let filter = doc! {"logical_expires_at": comparison(plan.expiry_operator), "$or": candidates};
    (plan, filter)
}

impl ReportingStore {
    // formal: core — Preserve the claim and ordered cleanup across the MongoDB cursor, worker lease and transaction. | crate::report_work_rules::report_claim_cleanup
    pub async fn claim_report_work(
        &self,
        slot: &str,
        holder: &str,
        projections_collection: &str,
        check_circuit: impl FnOnce(u64) -> Result<()>,
    ) -> Result<Option<ReportLease>> {
        let at = now();
        check_circuit(at)?;
        // Retained jobs use different states so predecessor workers cannot
        // claim them and replace their fixed retention with the legacy TTL.
        let (claim, filter) = report_claim_filter(at);
        if self
            .collection(JOBS)
            .find_one(filter.clone())
            .projection(doc! {"_id": 1})
            .max_time(DB_DEADLINE)
            .await
            .map_err(unavailable)?
            .is_none()
        {
            return Ok(None);
        }
        if !self.lease(slot, holder, claim.slot_seconds).await? {
            return Ok(None);
        }
        let d = self
            .collection(JOBS)
            .find_one_and_update(
                filter,
                vec![doc! {"$set":{"state":{"$cond":[{"$eq":["$kind",VIEW_KIND]},claim.candidates[3].state,claim.candidates[1].state]},
                "lease_holder":holder,"lease_until":(at + claim.slot_seconds) as i64,"bytes":0_i64,
                "generation":{"$add":["$generation",claim.generation_step]}}}],
            )
            .sort(doc! {"created_at":1})
            .return_document(ReturnDocument::After)
            .max_time(DB_DEADLINE)
            .await
            .map_err(unavailable)?;
        let Some(d) = d else {
            self.release(slot, holder).await?;
            return Ok(None);
        };
        let mut report: Report = decode(&d)?;
        tracing::debug!(
            target: "cma::store::usage_reports::work",
            report_id = %report.report_id,
            queue_delay_seconds = at.saturating_sub(report.as_of),
            "sandbox report claimed"
        );
        report.as_of = at;
        report.measurement_cutoff = at.saturating_sub(FINALIZATION_DELAY_SECONDS);
        report.effective_range = report.query.effective_range(at);
        let view = if matches!(
            report_snapshot_kind(Some(d.get_str("kind").ok())),
            SnapshotKind::Retained
        ) {
            report.expires_at = u64::try_from(d.get_i64("retain_until").map_err(unavailable)?)
                .map_err(unavailable)?;
            Some(ViewLease {
                key: d.get_str("view_key").map_err(unavailable)?.into(),
                revision: d.get_i64("view_revision").map_err(unavailable)?,
            })
        } else {
            report.expires_at = at + REPORT_TTL_SECONDS;
            None
        };
        let lease = ReportLease {
            report,
            holder: holder.into(),
            generation: d.get_i64("generation").map_err(unavailable)?,
            slot: slot.into(),
            view,
        };
        // Cleanup is fenced in the same read-model transaction as the lease.
        // A delayed former worker cannot erase its successor's cached rows.
        let previous_projection = d.contains_key(GENERATION_FIELD);
        tx::run(&self.client, (self, &lease, previous_projection, projections_collection), |&(store, lease, previous_projection, projections_collection), session| {
            Box::pin(async move {
        let changed = store
            .collection(JOBS)
            .update_one(lease.fence(), doc! {"$set":{"bytes":0_i64,"row_count":0_i64,"chart_count":0_i64,"record":encode(&lease.report)?,"logical_expires_at":lease.report.expires_at as i64,"expires_at":mongodb::bson::Bson::Null},
                "$unset":{GENERATION_FIELD:"",MANIFEST_FIELD:""}})
            .session(&mut *session)
            .await
            .map_err(tx::mongo)?
            .matched_count;
        if !view_finish_ack(changed) {
            return Err(MetricsError::Unavailable.into());
        }
        for family in report_claim_cleanup(previous_projection).into_iter().flatten() {
            let collection = match family {
                ReportCleanupFamily::Rows => ROWS,
                ReportCleanupFamily::Charts => CHARTS,
                ReportCleanupFamily::Projection => projections_collection,
            };
            store.collection(collection)
                .delete_many(doc! {"report_id":&lease.report.report_id})
                .session(&mut *session)
                .await
                .map_err(tx::mongo)?;
        }
                Ok(())
            })
        }, self.transaction_policy).await?;
        Ok(Some(lease))
    }
    // formal: core — Encode the original report sort plan before the BSON driver write. | crate::report_work_rules::report_row_sort_plan
    pub async fn write_classified_report_rows(
        &self,
        lease: &ReportLease,
        rows: &[(Row, &'static str)],
        charts: Vec<mongodb::bson::RawDocumentBuf>,
        max_report_bytes: i64,
    ) -> Result<()> {
        let rows = rows
            .iter()
            .map(|(row, status_sort)| {
                mongodb::bson::RawDocumentBuf::try_from(&row_document_with_status(
                    &lease.report,
                    row,
                    Some(status_sort),
                )?)
                .map_err(unavailable)
            })
            .collect::<Result<Vec<_>>>()?;
        self.write_encoded_report_chunk(lease, rows, charts, max_report_bytes)
            .await
    }

    // formal: core — Use actual BSON byte sizes and the proved chunk writes in the original MongoDB transaction. | crate::report_work_rules::report_chunk_writes
    pub async fn write_encoded_report_chunk(
        &self,
        lease: &ReportLease,
        rows: Vec<mongodb::bson::RawDocumentBuf>,
        charts: Vec<mongodb::bson::RawDocumentBuf>,
        max_report_bytes: i64,
    ) -> Result<()> {
        // These exact bytes are also inserted below. Counting preencoded
        // documents avoids rebuilding large chart trees merely to budget them.
        let bytes = rows.iter().chain(&charts).try_fold(0_i64, |n, d| {
            report_chunk_add(n, d.as_bytes().len() as i64).ok_or(MetricsError::Busy)
        })?;
        if !report_chunk_admitted(bytes, max_report_bytes) {
            return Err(MetricsError::Busy);
        }
        tx::run(
            &self.client,
            (self, lease, &rows, &charts, bytes, max_report_bytes),
            |&(store, lease, rows, charts, bytes, max_report_bytes), session| {
                Box::pin(async move {
                    // Raw BSON sizes are nonnegative and the checked sum fits the limit.
                    let writes =
                        report_chunk_writes(bytes, max_report_bytes, rows.len(), charts.len());
                    // Keep the server-time lease expression and byte expression together;
                    // inserting another $expr into the lease filter would discard expiry.
                    let fence = doc! {"$and":[lease.fence(), {
                    GENERATION_FIELD:{"$exists":false},
                    "bytes":{"$lte":writes.room},
                    "$expr":{"$lte":[{"$add":["$bytes",bytes]},"$reserved_bytes"]}}]};
                    let updated = store
            .collection(JOBS)
            .update_one(
                fence,
                doc! {"$inc":{"bytes":bytes,"row_count":writes.rows,"chart_count":writes.charts}},
            )
            .session(&mut *session)
            .await
            .map_err(tx::mongo)?;
                    if !view_finish_ack(updated.matched_count) {
                        return Err(MetricsError::Busy.into());
                    }
                    if writes.insert_rows {
                        store
                            .collection(ROWS)
                            .clone_with_type::<mongodb::bson::RawDocumentBuf>()
                            .insert_many(rows)
                            .session(&mut *session)
                            .await
                            .map_err(tx::mongo)?;
                    }
                    if writes.insert_charts {
                        store
                            .collection(CHARTS)
                            .clone_with_type::<mongodb::bson::RawDocumentBuf>()
                            .insert_many(charts)
                            .session(&mut *session)
                            .await
                            .map_err(tx::mongo)?;
                    }
                    Ok(())
                })
            },
            self.transaction_policy,
        )
        .await
    }
    /// Make one interrupted first generation reclaimable using the ordinary
    /// takeover path. Its reservation, partial rows and view pointer stay fenced.
    // formal: core — Apply the proved deferral to the MongoDB lease and original reporting clock. | crate::report_work_rules::report_pressure_deferral
    pub async fn defer_report_for_pressure(&self, lease: &ReportLease) -> Result<bool> {
        let Some(plan) = report_pressure_deferral(lease.generation) else {
            return Ok(false);
        };
        let mut filter = lease.fence();
        // Leave room for the next generation within the observation window.
        filter.insert(
            "created_at",
            doc! {"$gte": now().saturating_sub(plan.recent_seconds) as i64},
        );
        filter.insert(
            "logical_expires_at",
            doc! {"$gt": (now() + plan.continuation_seconds) as i64},
        );
        let result = self
            .collection(JOBS)
            .find_one_and_update(
                filter,
                vec![doc! {"$set":{
                    "lease_holder":"",
                    "lease_until":{"$add":[server_seconds(),plan.retry_seconds]},
                }}],
            )
            .projection(doc! {"_id":1})
            .max_time(DB_DEADLINE)
            .await
            .map_err(unavailable)?;
        if result.is_none() {
            return Ok(false);
        }
        self.release(&lease.slot, &lease.holder).await?;
        Ok(true)
    }

    // formal: core — The MongoDB publication applies the proved retained view finalization; the application releases its worker after commit. | crate::report_view_finish_rules::view_finish
    async fn finish_work_view(
        &self,
        lease: &ReportLease,
        report: &Report,
        success: bool,
        notifications: &ReportNotifications,
    ) -> Result<()> {
        let view = lease.view.as_ref().ok_or(MetricsError::Unavailable)?;
        self.finish_view(ViewFinishRequest {
            key: &view.key,
            revision: view.revision,
            leased_report: &lease.report,
            generation: lease.generation,
            holder: &lease.holder,
            report,
            success,
        })
        .await?;
        self.release(&lease.slot, &lease.holder).await?;
        notifications.finished(&report.report_id);
        Ok(())
    }

    // formal: core — Publish the proved terminal report fields and expiry through the original MongoDB fences. | crate::report_work_rules::report_finish_plan
    pub async fn finish_report_work(
        &self,
        lease: &ReportLease,
        mut report: Report,
        success: bool,
        notifications: &ReportNotifications,
    ) -> Result<()> {
        let plan = report_finish_plan(
            success,
            lease.view.as_ref().map(|_| lease.report.expires_at),
        );
        report.status = plan.report_status;
        report.report_complete = plan.complete;
        if let Some(expiry) = plan.retained_expiry {
            report.expires_at = expiry;
            return self
                .finish_work_view(lease, &report, success, notifications)
                .await;
        }
        report.expires_at = now() + REPORT_TTL_SECONDS;
        let state = plan.ordinary_state;
        let result = self
            .collection(JOBS)
            .update_one(
                lease.fence(),
                // A terminal report cannot grow: retain its actual cache bytes,
                // not its maximum work reservation, throughout the cache TTL.
                vec![doc! {"$set":{"record":{"$literal":encode(&report)?},"state":state,"lease_until":0_i64,"reserved_bytes":"$bytes","logical_expires_at":report.expires_at as i64,"expires_at":mongodb::bson::Bson::Null}}],
            )
            .await
            .map_err(unavailable)?;
        self.release(&lease.slot, &lease.holder).await?;
        if !view_finish_ack(result.matched_count) {
            return Err(MetricsError::Unavailable);
        }
        notifications.finished(&report.report_id);
        Ok(())
    }
}
impl ReportLease {
    // formal: core — Render the proved report identity, generation, holder, state and clock comparisons. | crate::report_work_rules::report_claim_fence
    pub fn fence(&self) -> Document {
        let fence = report_claim_fence(
            &self.report.report_id,
            self.generation,
            &self.holder,
            self.view.is_some(),
        );
        let compare = |field| {
            let mut condition = Document::new();
            condition.insert(
                fence.later_than,
                vec![mongodb::bson::Bson::from(field), server_seconds().into()],
            );
            condition
        };
        doc! {"_id":fence.report_id,"generation":fence.generation,"lease_holder":fence.holder,
        "state":fence.state,
        "$expr":{"$and":[compare(fence.lease_time_field),compare(fence.report_time_field)]}}
    }
}
// formal: no decision — Project the fixed MongoDB server-time expression to whole seconds.
fn server_seconds() -> Document {
    doc! {"$toLong":{"$divide":[{"$toLong":"$$NOW"},1000_i64]}}
}
// formal: core — Apply the proved retained identity and lifecycle omission to the BSON encoder. | crate::report_work_rules::report_row_storage
pub fn row_document_with_status(
    report: &Report,
    row: &Row,
    status_sort: Option<&str>,
) -> Result<Document> {
    let (sorts, nulls) = row_sort_keys_with_status(row, status_sort);
    // Persisted report rows must never include the response-only lifecycle
    // projection so rolling predecessor replicas with strict Row decoding
    // never fail with 503 Unavailable.
    let storage = report_row_storage(
        &report.report_id,
        &row.sandbox_id,
        &row.owner.subject,
        row.lifecycle.is_some(),
    );
    let record = if storage.strip_lifecycle {
        let mut persisted = row.clone();
        persisted.lifecycle = None;
        encode(&persisted)?
    } else {
        encode(row)?
    };
    Ok(
        doc! {"_id":format!("{}:{}",storage.report_id,storage.sandbox_id),"document_schema_version":storage.schema,"report_id":storage.report_id,
        "sandbox_id":storage.sandbox_id,"owner":storage.owner,"sorts":sorts,"nulls":nulls,"expires_at":expires(report.expires_at+storage.cleanup_grace),"record":record},
    )
}
// formal: core — Render the proved sort fields and exact floating-point bits as BSON. | crate::report_work_rules::report_row_sort_plan
pub fn row_sort_keys_with_status(row: &Row, status_sort: Option<&str>) -> (Document, Document) {
    let mut sorts = Document::new();
    let mut nulls = Document::new();
    let plan = report_row_sort_plan(ReportSortFields {
        name: &row.name,
        owner: &row.owner.subject,
        status_override: status_sort,
        status_fallback: fallback_sort_key(row),
        last_activity: row.last_activity_at,
        cpu_mean: row.measured.cpu.mean.map(f64::to_bits),
        memory_mean: row.measured.memory.mean.map(f64::to_bits),
        disk_latest: row.measured.disk.latest.map(f64::to_bits),
        allocated_cpu: row.allocated_period.cpu_core_hours.to_bits(),
        allocated_memory: row.allocated_period.memory_gib_hours.to_bits(),
        allocated_disk: row.allocated_period.disk_gib_hours.to_bits(),
    });
    for (key, value) in plan {
        let value: Bson = match value {
            ReportSortValue::Lowercase(text) => text.to_lowercase().into(),
            ReportSortValue::Text(text) => text.into(),
            ReportSortValue::Signed(number) => number.into(),
            ReportSortValue::Number(bits) => f64::from_bits(bits).into(),
            ReportSortValue::Missing => Bson::Null,
        };
        nulls.insert(key, matches!(value, Bson::Null));
        sorts.insert(key, value);
    }
    (sorts, nulls)
}

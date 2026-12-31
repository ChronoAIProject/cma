use super::{aggregate_projections, *};
use crate::store::transaction_scope as tx;
use layer2_core::sandbox_metrics::{Report, ReportStatus, Row, Sort};
use mongodb::options::ReturnDocument;
pub(crate) struct ReportLease {
    pub report: Report,
    pub holder: String,
    pub generation: i64,
    pub slot: String,
    pub view: Option<ViewLease>,
}
impl ReportingStore {
    // formal: no decision — Subscribe to the Usage channel and wake the Tokio test waiter.
    pub(crate) fn report_work(&self) -> tokio::sync::watch::Receiver<()> {
        let worker = self.notifications.report_work();
        #[cfg(test)]
        self.report_worker_subscription.notify_one();
        worker
    }

    #[cfg(test)]
    pub(super) async fn wait_for_report_worker(&self) {
        while !self.report_worker_subscribed() {
            self.report_worker_subscription.notified().await;
        }
    }

    #[cfg(test)]
    pub(super) fn report_worker_subscribed(&self) -> bool {
        self.notifications.worker_count() > 0
    }

    pub(crate) async fn claim_report(
        &self,
        slot: &str,
        holder: &str,
    ) -> Result<Option<ReportLease>> {
        let at = now();
        self.check_circuit(at)?;
        // Retained jobs use different states so predecessor workers cannot
        // claim them and replace their fixed retention with the legacy TTL.
        let filter = doc! {"logical_expires_at":{"$gt":at as i64},"$or":[
        {"state":"pending"},{"state":"running","lease_until":{"$lte":at as i64}},
        {"kind":views::VIEW_KIND,"state":"view_pending"},
        {"kind":views::VIEW_KIND,"state":"view_running","lease_until":{"$lte":at as i64}}]};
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
        if !self.lease(slot, holder, 70).await? {
            return Ok(None);
        }
        let d = self
            .collection(JOBS)
            .find_one_and_update(
                filter,
                vec![doc! {"$set":{"state":{"$cond":[{"$eq":["$kind",views::VIEW_KIND]},"view_running","running"]},
                "lease_holder":holder,"lease_until":(at+70) as i64,"bytes":0_i64,
                "generation":{"$add":["$generation",1_i64]}}}],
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
            report_id = %report.report_id,
            queue_delay_seconds = at.saturating_sub(report.as_of),
            "sandbox report claimed"
        );
        report.as_of = at;
        report.measurement_cutoff =
            at.saturating_sub(layer2_core::sandbox_metrics::FINALIZATION_DELAY_SECONDS);
        report.effective_range = report.query.effective_range(at);
        let view = if d.get_str("kind").ok() == Some(views::VIEW_KIND) {
            report.expires_at = u64::try_from(d.get_i64("retain_until").map_err(unavailable)?)
                .map_err(unavailable)?;
            Some(ViewLease {
                key: d.get_str("view_key").map_err(unavailable)?.into(),
                revision: d.get_i64("view_revision").map_err(unavailable)?,
            })
        } else {
            report.expires_at = at + layer2_core::sandbox_metrics::REPORT_TTL_SECONDS;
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
        let previous_projection = d.contains_key(aggregate_projections::GENERATION_FIELD);
        tx::run(&self.client, (self, &lease, previous_projection), |&(store, lease, previous_projection), session| {
            Box::pin(async move {
        if store
            .collection(JOBS)
            .update_one(lease.fence(), doc! {"$set":{"bytes":0_i64,"row_count":0_i64,"chart_count":0_i64,"record":encode(&lease.report)?,"logical_expires_at":lease.report.expires_at as i64,"expires_at":mongodb::bson::Bson::Null},
                "$unset":{aggregate_projections::GENERATION_FIELD:"",aggregate_projections::MANIFEST_FIELD:""}})
            .session(&mut *session)
            .await
            .map_err(tx::mongo)?
            .matched_count
            != 1
        {
            return Err(MetricsError::Unavailable.into());
        }
        let projections = previous_projection.then_some(aggregate_projections::COLLECTION);
        for collection in [ROWS, CHARTS].into_iter().chain(projections) {
            store.collection(collection)
                .delete_many(doc! {"report_id":&lease.report.report_id})
                .session(&mut *session)
                .await
                .map_err(tx::mongo)?;
        }
                Ok(())
            })
        }).await?;
        Ok(Some(lease))
    }
    #[cfg(test)]
    pub(crate) async fn write_report_chunk(
        &self,
        lease: &ReportLease,
        rows: &[Row],
        charts: Vec<Document>,
    ) -> Result<()> {
        let charts = charts
            .iter()
            .map(|d| mongodb::bson::RawDocumentBuf::try_from(d).map_err(unavailable))
            .collect::<Result<Vec<_>>>()?;
        self.write_prepared_report_chunk(lease, rows, charts).await
    }

    pub(crate) async fn write_classified_report_chunk(
        &self,
        lease: &ReportLease,
        rows: &[(Row, &'static str)],
        charts: Vec<mongodb::bson::RawDocumentBuf>,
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
        self.write_encoded_report_chunk(lease, rows, charts).await
    }

    #[cfg(test)]
    pub(crate) async fn write_prepared_report_chunk(
        &self,
        lease: &ReportLease,
        rows: &[Row],
        charts: Vec<mongodb::bson::RawDocumentBuf>,
    ) -> Result<()> {
        let rows = rows
            .iter()
            .map(|row| {
                mongodb::bson::RawDocumentBuf::try_from(&row_document(&lease.report, row)?)
                    .map_err(unavailable)
            })
            .collect::<Result<Vec<_>>>()?;
        self.write_encoded_report_chunk(lease, rows, charts).await
    }

    async fn write_encoded_report_chunk(
        &self,
        lease: &ReportLease,
        rows: Vec<mongodb::bson::RawDocumentBuf>,
        charts: Vec<mongodb::bson::RawDocumentBuf>,
    ) -> Result<()> {
        // These exact bytes are also inserted below. Counting preencoded
        // documents avoids rebuilding large chart trees merely to budget them.
        let bytes = rows.iter().chain(&charts).try_fold(0_i64, |n, d| {
            n.checked_add(d.as_bytes().len() as i64)
                .ok_or(MetricsError::Busy)
        })?;
        if bytes > self.budgets.report_bytes {
            return Err(MetricsError::Busy);
        }
        tx::run(
            &self.client,
            (self, lease, &rows, &charts, bytes),
            |&(store, lease, rows, charts, bytes), session| {
                Box::pin(async move {
                    let row_count = rows.len() as i64;
                    let chart_count = charts.len() as i64;
                    // Keep the server-time lease expression and byte expression together;
                    // inserting another $expr into the lease filter would discard expiry.
                    let fence = doc! {"$and":[lease.fence(), {
                    aggregate_projections::GENERATION_FIELD:{"$exists":false},
                    "bytes":{"$lte":store.budgets.report_bytes-bytes},
                    "$expr":{"$lte":[{"$add":["$bytes",bytes]},"$reserved_bytes"]}}]};
                    let updated = store
            .collection(JOBS)
            .update_one(
                fence,
                doc! {"$inc":{"bytes":bytes,"row_count":row_count,"chart_count":chart_count}},
            )
            .session(&mut *session)
            .await
            .map_err(tx::mongo)?;
                    if updated.matched_count != 1 {
                        return Err(MetricsError::Busy.into());
                    }
                    if !rows.is_empty() {
                        store
                            .collection(ROWS)
                            .clone_with_type::<mongodb::bson::RawDocumentBuf>()
                            .insert_many(rows)
                            .session(&mut *session)
                            .await
                            .map_err(tx::mongo)?;
                    }
                    if !charts.is_empty() {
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
        )
        .await
    }
    /// Make one interrupted first generation reclaimable using the ordinary
    /// takeover path. Its reservation, partial rows and view pointer stay fenced.
    pub(crate) async fn defer_for_pressure(&self, lease: &ReportLease) -> Result<bool> {
        if lease.generation != 1 {
            return Ok(false);
        }
        let mut filter = lease.fence();
        // Leave room for the next generation within the observation window.
        filter.insert("created_at", doc! {"$gte": now().saturating_sub(30) as i64});
        filter.insert("logical_expires_at", doc! {"$gt": (now() + 70) as i64});
        let result = self
            .collection(JOBS)
            .find_one_and_update(
                filter,
                vec![doc! {"$set":{
                    "lease_holder":"",
                    "lease_until":{"$add":[server_seconds(),5_i64]},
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

    // formal: core — The MongoDB publication applies the proved retained view finalization; the application releases its worker after commit. | cma_usage::report_view_finish_rules::view_finish
    pub(super) async fn finish_view(
        &self,
        lease: &ReportLease,
        report: &Report,
        success: bool,
    ) -> Result<()> {
        let view = lease.view.as_ref().ok_or(MetricsError::Unavailable)?;
        self.persistence
            .finish_view(cma_usage::ViewFinishRequest {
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
        self.notifications.finished(&report.report_id);
        Ok(())
    }

    pub(crate) async fn finish_report(
        &self,
        lease: &ReportLease,
        mut report: Report,
        success: bool,
    ) -> Result<()> {
        report.status = if success {
            ReportStatus::Ready
        } else {
            ReportStatus::Failed
        };
        report.report_complete = success;
        if lease.view.is_some() {
            report.expires_at = lease.report.expires_at;
            return self.finish_view(lease, &report, success).await;
        }
        report.expires_at = now() + layer2_core::sandbox_metrics::REPORT_TTL_SECONDS;
        let state = if success { "ready" } else { "failed" };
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
        if result.matched_count != 1 {
            return Err(MetricsError::Unavailable);
        }
        self.notifications.finished(&report.report_id);
        Ok(())
    }
}
impl ReportLease {
    pub(super) fn fence(&self) -> Document {
        doc! {"_id":&self.report.report_id,"generation":self.generation,"lease_holder":&self.holder,
        "state":if self.view.is_some() {"view_running"} else {"running"},
        "$expr":{"$and":[{"$gt":["$lease_until",server_seconds()]},
            {"$gt":["$logical_expires_at",server_seconds()]}]}}
    }
}
pub(super) fn server_seconds() -> Document {
    doc! {"$toLong":{"$divide":[{"$toLong":"$$NOW"},1000_i64]}}
}
#[cfg(test)]
pub(super) fn row_document(report: &Report, row: &Row) -> Result<Document> {
    row_document_with_status(report, row, None)
}
pub(super) fn row_document_with_status(
    report: &Report,
    row: &Row,
    status_sort: Option<&str>,
) -> Result<Document> {
    let (sorts, nulls) = row_sort_keys_with_status(row, status_sort);
    // Persisted report rows must never include the response-only lifecycle
    // projection so rolling predecessor replicas with strict Row decoding
    // never fail with 503 Unavailable.
    let record = if row.lifecycle.is_some() {
        let mut persisted = row.clone();
        persisted.lifecycle = None;
        encode(&persisted)?
    } else {
        encode(row)?
    };
    Ok(
        doc! {"_id":format!("{}:{}",report.report_id,row.sandbox_id),"document_schema_version":1_i64,"report_id":&report.report_id,
        "sandbox_id":&row.sandbox_id,"owner":&row.owner.subject,"sorts":sorts,"nulls":nulls,"expires_at":expires(report.expires_at+60),"record":record},
    )
}
#[cfg(test)]
pub(super) fn row_sort_keys(row: &Row) -> (Document, Document) {
    row_sort_keys_with_status(row, None)
}
pub(super) fn row_sort_keys_with_status(
    row: &Row,
    status_sort: Option<&str>,
) -> (Document, Document) {
    let mut sorts = Document::new();
    let mut nulls = Document::new();
    let allocated = |value: f64| value.is_finite().then_some(value.into());
    for sort in Sort::ALL {
        let value = match sort {
            Sort::Name => Some(row.name.to_lowercase().into()),
            Sort::Owner => Some(row.owner.subject.clone().into()),
            Sort::Status => Some(
                status_sort
                    .unwrap_or_else(|| super::lifecycle::ReportStatusClass::fallback_sort_key(row))
                    .to_owned()
                    .into(),
            ),
            Sort::LastActivityAt => row.last_activity_at.map(|v| (v as i64).into()),
            Sort::CpuMeanCores => row.measured.cpu.mean.map(Into::into),
            Sort::MemoryMeanBytes => row.measured.memory.mean.map(Into::into),
            Sort::DiskLatestBytes => row.measured.disk.latest.map(Into::into),
            Sort::AllocatedCpuCoreHours => allocated(row.allocated_period.cpu_core_hours),
            Sort::AllocatedMemoryGibHours => allocated(row.allocated_period.memory_gib_hours),
            Sort::AllocatedDiskGibHours => allocated(row.allocated_period.disk_gib_hours),
        };
        nulls.insert(sort.key(), value.is_none());
        sorts.insert(sort.key(), value.unwrap_or(mongodb::bson::Bson::Null));
    }
    (sorts, nulls)
}

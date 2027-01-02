//! Bind report job persistence to the existing application circuit, budget and notifications.
#[cfg(test)]
use super::unavailable;
use super::{aggregate_projections, ReportingStore};
pub(crate) use cma_usage::report_work::ReportLease;
use cma_usage::sandbox_metrics::{Report, Result, Row};
#[cfg(test)]
use mongodb::bson::Document;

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

    // formal: blocked — Apply the MongoDB reporter and original circuit to Usage's report_claim_cleanup and report_claim_fence. | aggregate_projection_takeover_and_budget_fallback_release_reservation
    pub(crate) async fn claim_report(
        &self,
        slot: &str,
        holder: &str,
    ) -> Result<Option<ReportLease>> {
        self.persistence
            .claim_report_work(slot, holder, aggregate_projections::COLLECTION, |at| {
                self.check_circuit(at)
            })
            .await
    }

    // formal: blocked — Pass the original application byte budget and raw MongoDB payloads to Usage's report_chunk_admitted. | aggregate_projection_takeover_and_budget_fallback_release_reservation
    pub(crate) async fn write_classified_report_chunk(
        &self,
        lease: &ReportLease,
        rows: &[(Row, &'static str)],
        charts: Vec<mongodb::bson::RawDocumentBuf>,
    ) -> Result<()> {
        self.persistence
            .write_classified_report_rows(lease, rows, charts, self.budgets.report_bytes)
            .await
    }

    // formal: blocked — Pass the original MongoDB lease to Usage's report_pressure_deferral. | pressure_defers_one_generation_without_publishing_partial_rows
    pub(crate) async fn defer_for_pressure(&self, lease: &ReportLease) -> Result<bool> {
        self.persistence.defer_report_for_pressure(lease).await
    }

    // formal: blocked — Apply the Usage report_finish_plan through MongoDB and the existing Tokio notifications. | parked_runtime_updates_classify_sort_persist_without_lifecycle_and_hydrate_live
    pub(crate) async fn finish_report(
        &self,
        lease: &ReportLease,
        report: Report,
        success: bool,
    ) -> Result<()> {
        self.persistence
            .finish_report_work(lease, report, success, &self.notifications)
            .await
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
        self.persistence
            .write_encoded_report_chunk(lease, rows, charts, self.budgets.report_bytes)
            .await
    }
}

#[cfg(test)]
pub(super) fn row_document(report: &Report, row: &Row) -> Result<Document> {
    cma_usage::report_work::row_document_with_status(report, row, None)
}

#[cfg(test)]
pub(super) fn row_sort_keys(row: &Row) -> (Document, Document) {
    cma_usage::report_work::row_sort_keys_with_status(row, None)
}

//! Publish a replacement only in the transaction that fences its final Ready state.
use super::*;
use crate::store::transaction_scope as tx;
use cma_usage::{
    report_finish::{
        pointer_fence, pointer_write, previous_view_write, report_finish_counts,
        report_finish_lifetime, report_finish_plan, retained_job_write,
    },
    report_retirement::report_retirement_fenced,
};
use layer2_core::sandbox_metrics::Report;
use views::READ_GRACE_SECONDS;

impl ReportingStore {
    // formal: blocked — MongoDB session executes the retained record and pointer writes. report_finish_counts, report_finish_lifetime and report_finish_plan prove the gates and intended outcome. | report_finish::report_finish_preserves_exact_terminal_writes
    pub(super) async fn finish_view(
        &self,
        lease: &ReportLease,
        report: &Report,
        success: bool,
    ) -> Result<()> {
        let view = lease.view.as_ref().ok_or(MetricsError::Unavailable)?;
        tx::run(
            &self.client,
            (self, lease, report, view, success),
            |&(store, lease, report, view, success), session| {
                Box::pin(async move {
                    let job = store
                        .collection(JOBS)
                        .find_one(lease.fence())
                        .session(&mut *session)
                        .await
                        .map_err(tx::mongo)?
                        .ok_or(MetricsError::Unavailable)?;
                    let at = now();
                    if success {
                        let expected = report
                            .summary
                            .as_ref()
                            .ok_or(MetricsError::Unavailable)?
                            .sandbox_count;
                        let rows = store
                            .collection(ROWS)
                            .count_documents(doc! {"report_id":&report.report_id})
                            .session(&mut *session)
                            .await
                            .map_err(tx::mongo)?;
                        let charts = store
                            .collection(CHARTS)
                            .count_documents(doc! {"report_id":&report.report_id})
                            .session(&mut *session)
                            .await
                            .map_err(tx::mongo)?;
                        if !report_finish_counts(
                            expected,
                            rows,
                            charts,
                            job.get_i64("row_count").ok(),
                            job.get_i64("chart_count").ok(),
                        ) {
                            return Err(MetricsError::Unavailable.into());
                        }
                    }
                    if !report_finish_lifetime(report.expires_at, lease.report.expires_at, at) {
                        return Err(MetricsError::Expired.into());
                    }
                    let pointer_filter = pointer_fence(&view.key, view.revision, &report.report_id);
                    let pointer = store
                        .collection(CONTROL)
                        .find_one(pointer_filter.clone())
                        .session(&mut *session)
                        .await
                        .map_err(tx::mongo)?
                        .ok_or(MetricsError::Unavailable)?;
                    let plan = report_finish_plan(Some((report.expires_at, at)), success);
                    let updated = store
                        .collection(JOBS)
                        .update_one(lease.fence(), retained_job_write(report, at, &plan)?)
                        .session(&mut *session)
                        .await
                        .map_err(tx::mongo)?;
                    if !report_retirement_fenced(updated.matched_count) {
                        return Err(MetricsError::Unavailable.into());
                    }
                    let change = pointer_write(&plan, report, lease.generation, at);
                    let changed = store
                        .collection(CONTROL)
                        .update_one(pointer_filter, change)
                        .session(&mut *session)
                        .await
                        .map_err(tx::mongo)?
                        .matched_count;
                    if !report_retirement_fenced(changed) {
                        return Err(MetricsError::Unavailable.into());
                    }
                    if plan.publish_pointer {
                        if let Ok(previous) = pointer.get_str("latest_id") {
                            let (filter, update) =
                                previous_view_write(previous, at + READ_GRACE_SECONDS);
                            store
                                .collection(JOBS)
                                .update_one(filter, update)
                                .session(&mut *session)
                                .await
                                .map_err(tx::mongo)?;
                        }
                    }
                    Ok(())
                })
            },
        )
        .await?;
        self.release(&lease.slot, &lease.holder).await?;
        self.notifications.finished(&report.report_id);
        Ok(())
    }
}

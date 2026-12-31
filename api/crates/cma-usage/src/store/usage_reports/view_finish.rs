//! Publish a replacement only in the transaction that fences its final Ready state.
use super::{control::server_seconds, encode, now, CHARTS, CONTROL, JOBS, ROWS};
use crate::{
    report_snapshot::VIEW_KIND,
    report_view_finish_rules::{
        view_finish, view_finish_ack, view_finish_counts, view_finish_lifetime,
        view_previous_retirement, READ_GRACE_SECONDS,
    },
    sandbox_metrics::{MetricsError, Report, Result},
    transaction_scope as tx, ReportingStore,
};
use mongodb::bson::{doc, Document};

pub struct ViewFinishRequest<'a> {
    pub key: &'a str,
    pub revision: i64,
    pub leased_report: &'a Report,
    pub generation: i64,
    pub holder: &'a str,
    pub report: &'a Report,
    pub success: bool,
}

impl ReportingStore {
    // formal: core — The MongoDB transaction and clock apply the proved publication counts, lease lifetime, update and retirement rules. | crate::report_view_finish_rules::view_finish
    pub async fn finish_view(&self, request: ViewFinishRequest<'_>) -> Result<()> {
        tx::run(
            &self.client,
            (self, request),
            |(store, request), session| {
                Box::pin(async move {
                    let job = store
                        .collection(JOBS)
                        .find_one(lease_filter(request))
                        .session(&mut *session)
                        .await
                        .map_err(tx::mongo)?
                        .ok_or(MetricsError::Unavailable)?;
                    let at = now();
                    let report = request.report;
                    if request.success {
                        let expected = report
                            .summary
                            .as_ref()
                            .ok_or(MetricsError::Unavailable)?
                            .sandbox_count;
                        let rows = store
                            .collection(ROWS)
                            .count_documents(doc! {"report_id": &report.report_id})
                            .session(&mut *session)
                            .await
                            .map_err(tx::mongo)?;
                        let charts = store
                            .collection(CHARTS)
                            .count_documents(doc! {"report_id": &report.report_id})
                            .session(&mut *session)
                            .await
                            .map_err(tx::mongo)?;
                        if !view_finish_counts(
                            expected,
                            rows,
                            charts,
                            job.get_i64("row_count").ok(),
                            job.get_i64("chart_count").ok(),
                        ) {
                            return Err(MetricsError::Unavailable.into());
                        }
                    }
                    if !view_finish_lifetime(report.expires_at, request.leased_report.expires_at, at)
                    {
                        return Err(MetricsError::Expired.into());
                    }
                    let write = view_finish(
                        request.key,
                        request.revision,
                        &report.report_id,
                        request.generation,
                        at,
                        report.expires_at,
                        request.success,
                    );
                    let pointer_filter = doc! {
                        "_id": write.key, "kind": VIEW_KIND, "revision": write.revision,
                        "active_id": write.report,
                    };
                    let pointer = store
                        .collection(CONTROL)
                        .find_one(pointer_filter.clone())
                        .session(&mut *session)
                        .await
                        .map_err(tx::mongo)?
                        .ok_or(MetricsError::Unavailable)?;
                    let changed = store
                        .collection(JOBS)
                        .update_one(
                            lease_filter(request),
                            vec![doc! {"$set": {
                                "record": {"$literal": encode(report)?},
                                "state": write.state, "lease_until": 0_i64,
                                "reserved_bytes": "$bytes", "generated_at": write.generated_at,
                                "retire_after": write.retire_after,
                            }}],
                        )
                        .session(&mut *session)
                        .await
                        .map_err(tx::mongo)?;
                    if !view_finish_ack(changed.matched_count) {
                        return Err(MetricsError::Unavailable.into());
                    }
                    let change = if write.publish_latest {
                        doc! {"$set": {
                            "latest_id": write.report, "latest_generation": write.generation,
                            "latest_retain_until": write.expiry, "generated_at": write.generated_at,
                        }, "$unset": {"active_id": ""}}
                    } else {
                        doc! {"$unset": {"active_id": ""}}
                    };
                    let changed = store
                        .collection(CONTROL)
                        .update_one(pointer_filter, change)
                        .session(&mut *session)
                        .await
                        .map_err(tx::mongo)?;
                    if !view_finish_ack(changed.matched_count) {
                        return Err(MetricsError::Unavailable.into());
                    }
                    if write.publish_latest {
                        if let Ok(previous) = pointer.get_str("latest_id") {
                            let retire_after = view_previous_retirement(at)
                                .unwrap_or_else(|| at + READ_GRACE_SECONDS);
                            store
                                .collection(JOBS)
                                .update_one(
                                    doc! {"_id": previous, "kind": VIEW_KIND, "state": "view_ready"},
                                    doc! {"$set": {"retire_after": retire_after as i64}},
                                )
                                .session(&mut *session)
                                .await
                                .map_err(tx::mongo)?;
                        }
                    }
                    Ok(())
                })
            },
            self.transaction_policy,
        )
        .await
    }
}

// formal: no decision — Encode the original retained job, lease holder, generation and server-time predicates.
fn lease_filter(request: &ViewFinishRequest<'_>) -> Document {
    doc! {
        "_id": &request.leased_report.report_id, "generation": request.generation,
        "lease_holder": request.holder, "state": "view_running",
        "$expr": {"$and": [
            {"$gt": ["$lease_until", server_seconds()]},
            {"$gt": ["$logical_expires_at", server_seconds()]},
        ]},
    }
}

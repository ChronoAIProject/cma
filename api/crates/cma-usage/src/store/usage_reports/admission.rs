//! Persist report admission under the supplied transaction and budget.
use super::{decode, encode, ReportNotifications};
use crate::report_admission_rules::{
    admission_capacity, admission_minute, admission_notice, pending_report, report_replacement,
    reuse_admission,
};
use crate::report_view_finish_rules::view_finish_ack;
use crate::sandbox_metrics::{
    query_hash, MetricsError, Report, ReportQuery, ReportStatus, Result, Scope,
};
use crate::{pool::DB_DEADLINE, transaction_scope as tx, ReportingStore};
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};

pub const JOBS: &str = "sandbox_usage_reports";
pub const CONTROL: &str = "sandbox_usage_report_control";

pub struct AdmissionBudget {
    pub global_bytes: i64,
    pub tenant_bytes: i64,
    pub report_bytes: i64,
    pub queue: u64,
}

pub struct AdmissionRequest<'a> {
    pub scope: &'a Scope,
    pub query: &'a ReportQuery,
    pub at: u64,
    pub hash: &'a str,
    pub replacement: Option<&'a Document>,
    pub budget: AdmissionBudget,
}

pub struct Admission {
    pub report: Report,
    pub reservation: Option<(u64, i64)>,
}

impl ReportingStore {
    // formal: core — The MongoDB reader uses the proved reuse rule after hashing the original scope, query and proved minute. | reuse_admission | admission_minute
    pub async fn submit_report_admission(
        &self,
        scope: Scope,
        query: ReportQuery,
        at: u64,
        budget: AdmissionBudget,
        notifications: &ReportNotifications,
        check_circuit: impl FnOnce(u64) -> Result<()>,
    ) -> Result<Report> {
        check_circuit(at)?;
        let hash = query_hash(&scope, &query, admission_minute(at))?;
        if let Some(report) = self.read_admitted_report(&hash, at).await? {
            return Ok(report);
        }
        self.commit_report_admission(
            &AdmissionRequest {
                scope: &scope,
                query: &query,
                at,
                hash: &hash,
                replacement: None,
                budget,
            },
            notifications,
        )
        .await
    }

    // formal: core — Wake the Tokio worker after MongoDB commits a new reservation, then log the proved tally. | admission_notice
    pub async fn commit_report_admission(
        &self,
        request: &AdmissionRequest<'_>,
        notifications: &ReportNotifications,
    ) -> Result<Report> {
        let Admission {
            report,
            reservation,
        } = tx::run(
            &self.client,
            (self, request),
            |&(store, request), session| Box::pin(store.admit_report(request, session)),
            self.transaction_policy,
        )
        .await?;
        if let Some((queued, global)) = reservation {
            notifications.wake();
            tracing::info!(target: "cma::store::usage_reports::admission",
                report_id = %report.report_id,
                queued_jobs = {
                    let (queued_jobs, _, overflow) =
                        admission_notice(queued, global, request.budget.report_bytes);
                    debug_assert!(!overflow, "attempt to add with overflow");
                    queued_jobs
                },
                reserved_bytes = admission_notice(queued, global, request.budget.report_bytes).1,
                "sandbox report admitted"
            );
        }
        Ok(report)
    }

    // formal: core — The MongoDB transaction applies the proved reuse, replacement, reservation and pending-report rules to its retained rows. | reuse_admission | report_replacement | view_finish_ack | admission_capacity | pending_report
    pub async fn admit_report(
        &self,
        request: &AdmissionRequest<'_>,
        session: &mut ClientSession,
    ) -> tx::Result<Admission> {
        let AdmissionRequest {
            scope,
            query,
            at,
            hash,
            replacement,
            ..
        } = *request;
        // Serialize admission across replicas without involving Agent sessions.
        self.collection(CONTROL)
            .update_one(doc! {"_id":"admission"}, doc! {"$inc":{"revision":1_i64}})
            .session(&mut *session)
            .await
            .map_err(tx::mongo)?;
        // A concurrent admission may have committed since the first
        // lookup or the previous attempt. Reuse it before charging the
        // reservation again, even when that job filled the budget.
        if replacement.is_none() {
            if let Some(existing) = self
                .collection(JOBS)
                .find_one(doc! {"query_hash":hash})
                .session(&mut *session)
                .await
                .map_err(tx::mongo)?
            {
                let report: Report = decode(&existing)?;
                reuse_admission(
                    report.status == ReportStatus::Failed,
                    existing.get_str("state").ok(),
                    report.expires_at,
                    at,
                )?;
                return Ok(Admission {
                    report,
                    reservation: None,
                });
            }
        }
        if let Some(previous) = replacement {
            // Release only this exact terminal/expired selection, atomically
            // with the replacement admission. Old descriptors and rows remain
            // addressable under their original report identity and TTL.
            let identity = report_replacement(
                previous.get_str("_id").map_err(tx::unavailable)?,
                hash,
                previous.get_i64("generation").map_err(tx::unavailable)?,
                previous.get_str("state").map_err(tx::unavailable)?,
                previous
                    .get_i64("logical_expires_at")
                    .map_err(tx::unavailable)?,
            );
            let expected = doc! {
                "_id": identity.id,
                "query_hash": identity.hash,
                "generation": identity.generation,
                "state": identity.state,
                "logical_expires_at": identity.expires,
            };
            let changed = self
                .collection(JOBS)
                .update_one(
                    expected,
                    doc! {"$set": {"query_hash": format!("replaced-selection:{}", identity.id)}},
                )
                .session(&mut *session)
                .await
                .map_err(tx::mongo)?;
            if !view_finish_ack(changed.matched_count) {
                return Err(tx::domain(MetricsError::Unavailable));
            }
        }
        // Sum each job's admitted reservation, including during a rolling
        // budget change. Counting jobs with this replica's current budget can
        // undercount existing larger reservations or exceed a nonmultiple cap.
        let mut reservations = self
            .collection(JOBS)
            .aggregate([
                doc! {"$match": {"reserved": true}},
                doc! {"$group": {
                    "_id": null,
                    "global": {"$sum": "$reserved_bytes"},
                    "tenant": {"$sum": {"$cond": [
                        {"$eq": ["$principal", {"$literal": &scope.principal}]},
                        "$reserved_bytes",
                        0_i64
                    ]}}
                }},
            ])
            .max_time(DB_DEADLINE)
            .session(&mut *session)
            .await
            .map_err(tx::mongo)?;
        let occupied = reservations
            .next(&mut *session)
            .await
            .transpose()
            .map_err(tx::mongo)?;
        let reserved = |key| -> tx::Result<i64> {
            occupied
                .as_ref()
                .map_or(Ok(0), |d| d.get_i64(key).map_err(tx::unavailable))
        };
        let global = reserved("global")?;
        let tenant = reserved("tenant")?;
        let queued = self
            .collection(JOBS)
            .count_documents(doc! {
                "state": {"$in": ["pending", "view_pending"]},
                "logical_expires_at": {"$gt": crate::diagnostic_bindings_rules::diagnostic_revision(at)},
            })
            .session(&mut *session)
            .await
            .map_err(tx::mongo)?;
        let (capacity, subtraction_overflow) = admission_capacity(
            global,
            tenant,
            request.budget.global_bytes,
            request.budget.tenant_bytes,
            request.budget.report_bytes,
            queued,
            request.budget.queue,
        );
        debug_assert!(!subtraction_overflow, "attempt to subtract with overflow");
        if let Err(error) = capacity {
            tracing::warn!(
                target: "cma::store::usage_reports::admission",
                global_bytes = global,
                tenant_bytes = tenant,
                queued_jobs = queued,
                global_limit = request.budget.global_bytes,
                tenant_limit = request.budget.tenant_bytes,
                queue_limit = request.budget.queue,
                "sandbox report admission budget exhausted"
            );
            return Err(tx::domain(error));
        }
        let id = format!("umr_{}", uuid::Uuid::new_v4().simple());
        let pending = pending_report(
            hash,
            &scope.principal,
            scope.admin,
            at,
            request.budget.report_bytes,
        );
        debug_assert!(!pending.expiry_overflow, "attempt to add with overflow");
        let report = Report {
            schema_version: 1,
            report_id: id.clone(),
            status: ReportStatus::Pending,
            report_complete: false,
            scope: scope.clone(),
            effective_range: query.effective_range(at),
            query: query.clone(),
            as_of: at,
            measurement_cutoff: pending.cutoff,
            expires_at: pending.expires,
            allocation_watermark: String::new(),
            mapping_revision: 0,
            available_from: None,
            tracking_started_at: None,
            warnings: Vec::new(),
            source_health: "pending".into(),
            summary: None,
            poll_url: format!("{}/reports/{id}", pending.prefix),
            retry_after_seconds: 2,
        };
        let d = doc! {"_id":&id,"document_schema_version":1_i64,"query_hash":pending.hash,"principal":pending.principal,"admin":pending.admin,
        "state":"pending","created_at":pending.created_storage,"lease_until":0_i64,"lease_holder":"","generation":0_i64,
        "logical_expires_at":pending.expires_storage,"reserved":true,"reserved_bytes":pending.reserved_bytes,
        "expires_at":mongodb::bson::Bson::Null,"bytes":0_i64,"record":encode(&report).map_err(tx::domain)?};
        self.collection(JOBS)
            .insert_one(d)
            .session(&mut *session)
            .await
            .map_err(tx::mongo)?;
        Ok(Admission {
            report,
            reservation: Some((queued, global)),
        })
    }
}

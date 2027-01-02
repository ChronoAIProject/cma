//! Admission holds both the old snapshot and its replacement against shared budgets.
use super::{decode, encode, expires, AdmissionBudget, CONTROL, JOBS};
use crate::{
    pool::DB_DEADLINE,
    report_snapshot::VIEW_KIND,
    report_view_admission_rules::{
        active_view, pointer_expires, report_reservation_room, report_view_capacity,
        report_view_pointer, report_view_revision, view_cutoff, view_expires, view_poll_prefix,
        view_queue_room, view_write, ActiveView, ViewCapacity, ViewPointer,
    },
    sandbox_metrics::{
        MetricsError, Report, ReportStatus, Result, Scope, ViewSelection,
        FINALIZATION_DELAY_SECONDS,
    },
    transaction_scope as tx, ReportingStore,
};
use mongodb::bson::{doc, Bson, Document};

pub struct ViewAdmission<'a> {
    pub scope: &'a Scope,
    pub selection: &'a ViewSelection,
    pub key: &'a str,
    pub at: u64,
    pub schema_version: i64,
    pub retain_seconds: u64,
    pub budget: AdmissionBudget,
}

impl ReportingStore {
    // formal: core — The MongoDB transaction uses the proved pointer, reservation and expiry decisions. | crate::report_view_admission_rules::report_view_pointer
    pub async fn enqueue_view(&self, request: ViewAdmission<'_>) -> Result<Report> {
        let ViewAdmission {
            scope,
            selection,
            key,
            at,
            schema_version,
            retain_seconds,
            budget,
        } = request;
        tx::run(
            &self.client,
            (self, scope, selection, at, key, schema_version, retain_seconds, &budget),
            |&(store, scope, selection, at, key, schema_version, retain_seconds, budget), session| {
                Box::pin(async move {
                    store.collection(CONTROL)
                        .update_one(doc! {"_id":"admission"}, doc! {"$inc":{"revision":1_i64}})
                        .session(&mut *session)
                        .await
                        .map_err(tx::mongo)?;
                    let pointer = store
                        .collection(CONTROL)
                        .find_one(doc! {"_id":key})
                        .session(&mut *session)
                        .await
                        .map_err(tx::mongo)?;
                    if let Some(pointer) = &pointer {
                        check_view_pointer(pointer, schema_version, scope).map_err(tx::domain)?;
                        let active = match active_view(pointer.get("active_id").map(Bson::as_str)) {
                            ActiveView::NoJob => None,
                            ActiveView::Job(active) => Some(active),
                            ActiveView::Malformed => return Err(tx::domain(MetricsError::Unavailable)),
                        };
                        if let Some(active) = active {
                            if let Some(job) = store.collection(JOBS).find_one(doc! {"_id":active,"kind":VIEW_KIND,
                                "state":{"$in":["view_pending","view_running"]},"logical_expires_at":{"$gt":at as i64}})
                                .session(&mut *session).await.map_err(tx::mongo)? {
                                let report: Report = decode(&job).map_err(tx::domain)?;
                                if !selection.matches(scope, &report).map_err(tx::domain)? {
                                    return Err(tx::domain(MetricsError::Unavailable));
                                }
                                return Ok(report);
                            }
                        }
                    } else {
                        let global = store
                            .collection(CONTROL)
                            .count_documents(doc! {"kind":VIEW_KIND})
                            .session(&mut *session)
                            .await
                            .map_err(tx::mongo)?;
                        let tenant = store
                            .collection(CONTROL)
                            .count_documents(doc! {"kind":VIEW_KIND,"principal":&scope.principal})
                            .session(&mut *session)
                            .await
                            .map_err(tx::mongo)?;
                        if !report_view_capacity(ViewCapacity::Pointers, global, tenant) {
                            return Err(tx::domain(MetricsError::Busy));
                        }
                    }
                    // Count even zero-byte and cleanup tombstones until Mongo actually
                    // removes them. Empty reports cannot evade metadata/count bounds.
                    let jobs = store
                        .collection(JOBS)
                        .count_documents(doc! {"kind":VIEW_KIND})
                        .session(&mut *session)
                        .await
                        .map_err(tx::mongo)?;
                    let tenant_jobs = store
                        .collection(JOBS)
                        .count_documents(doc! {"kind":VIEW_KIND,"principal":&scope.principal})
                        .session(&mut *session)
                        .await
                        .map_err(tx::mongo)?;
                    if !report_view_capacity(ViewCapacity::Jobs, jobs, tenant_jobs) {
                        return Err(tx::domain(MetricsError::Busy));
                    }
                    let mut reservations = store.collection(JOBS).aggregate([
                        doc! {"$match":{"reserved":true}},
                        doc! {"$group":{"_id":null,"global":{"$sum":"$reserved_bytes"},
                            "tenant":{"$sum":{"$cond":[{"$eq":["$principal",{"$literal":&scope.principal}]},"$reserved_bytes",0_i64]}}}},
                    ]).max_time(DB_DEADLINE).session(&mut *session).await.map_err(tx::mongo)?;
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
                    let queued = store.collection(JOBS).count_documents(doc! {"state":{"$in":["pending","view_pending"]},"logical_expires_at":{"$gt":at as i64}})
                        .session(&mut *session).await.map_err(tx::mongo)?;
                    if !report_reservation_room(reserved("global")?, budget.global_bytes, budget.report_bytes)
                        || !report_reservation_room(reserved("tenant")?, budget.tenant_bytes, budget.report_bytes)
                        || !view_queue_room(queued, budget.queue)
                    {
                        return Err(tx::domain(MetricsError::Busy));
                    }
                    let prior_revision = pointer
                        .as_ref()
                        .map(|d| d.get_i64("revision").map_err(tx::unavailable))
                        .transpose()?;
                    let revision = report_view_revision(prior_revision)
                        .ok_or_else(|| tx::domain(MetricsError::Unavailable))?;
                    let id = format!("umr_{}", uuid::Uuid::new_v4().simple());
                    let retain_until = view_expires(at, retain_seconds)
                        .ok_or_else(|| tx::domain(MetricsError::Unavailable))?;
                    let prefix = view_poll_prefix(scope.admin);
                    let report = Report {
                        schema_version: 1,
                        report_id: id.clone(),
                        status: ReportStatus::Pending,
                        report_complete: false,
                        scope: scope.clone(),
                        query: selection.query.clone(),
                        effective_range: selection.query.effective_range(at),
                        as_of: at,
                        measurement_cutoff: view_cutoff(at, FINALIZATION_DELAY_SECONDS),
                        expires_at: retain_until,
                        allocation_watermark: String::new(),
                        mapping_revision: 0,
                        available_from: None,
                        tracking_started_at: None,
                        warnings: Vec::new(),
                        source_health: "pending".into(),
                        summary: None,
                        poll_url: format!("{prefix}/reports/{id}"),
                        retry_after_seconds: 2,
                    };
                    let write = view_write(
                        key, revision, &id, (&scope.principal, scope.admin), at,
                        retain_until, budget.report_bytes,
                    );
                    let job = doc! {
                        "_id": write.job_id, "document_schema_version": 1_i64,
                        "kind": VIEW_KIND, "view_key": write.key, "view_revision": write.revision,
                        "query_hash": format!("{}:{}", write.key, write.revision),
                        "principal": write.principal, "admin": write.admin,
                        "state": "view_pending", "created_at": write.created_at,
                        "lease_until": 0_i64, "lease_holder": "", "generation": 0_i64,
                        "logical_expires_at": write.retain_until,
                        "retain_until": write.retain_until, "reserved": true,
                        "reserved_bytes": write.reserved_bytes, "expires_at": Bson::Null,
                        "bytes": 0_i64, "row_count": 0_i64, "chart_count": 0_i64,
                        "record": encode(&report).map_err(tx::domain)?,
                    };
                    store.collection(JOBS)
                        .insert_one(job)
                        .session(&mut *session)
                        .await
                        .map_err(tx::mongo)?;
                    let pointer_expiry = match pointer_expires(retain_until) {
                        Some(expiry) => expiry,
                        // Keep the existing overflow behavior of the persisted TTL expression.
                        None => retain_until + 86_400,
                    };
                    store.collection(CONTROL)
                        .update_one(doc! {"_id": write.key}, doc! {
                            "$setOnInsert": {"document_schema_version": schema_version},
                            "$set": {
                                "kind": VIEW_KIND, "principal": write.principal, "admin": write.admin,
                                "revision": write.revision, "active_id": write.job_id,
                                "expires_at": expires(pointer_expiry),
                            },
                        })
                        .upsert(true)
                        .session(&mut *session)
                        .await
                        .map_err(tx::mongo)?;
                    Ok(report)
                })
            },
            self.transaction_policy,
        )
        .await
    }
}

// formal: core — Read the typed BSON fields and wire them to report_view_pointer. | crate::report_view_admission_rules::report_view_pointer
pub fn check_view_pointer(pointer: &Document, version: i64, scope: &Scope) -> Result<()> {
    let fields = ViewPointer {
        version: pointer.get_i64("document_schema_version").ok(),
        kind: pointer.get_str("kind").ok(),
        principal: pointer.get_str("principal").ok(),
        admin: pointer.get_bool("admin").ok(),
    };
    report_view_pointer(fields, version, VIEW_KIND, &scope.principal, scope.admin)
        .then_some(())
        .ok_or(MetricsError::Unavailable)
}

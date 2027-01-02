//! Hydrate report rows with one bounded read of their live lifecycle state.
use std::collections::HashMap;

use cma_sandbox_domain::lease::MajorOpKind;
use futures_util::TryStreamExt;
use mongodb::bson::{doc, Document};

use crate::{
    pool::DB_DEADLINE,
    report_lifecycle_rules::{
        hydration_has_rows, hydration_reply, hydration_source, lifecycle_batch_size,
        retained_status_sort, row_lifecycle, HydrationSource, LiveObservation, LiveStatus,
        RetainedLifecycle, RowLifecycle,
    },
    sandbox_metrics::{Result, Row, UsageLifecycleAvailability, UsageMetricLifecycle},
    ReportingStore,
};

pub struct LifecycleRead {
    pub id: String,
    pub owner: String,
    pub status: &'static str,
    pub operation: Option<MajorOpKind>,
    pub parked: bool,
}

pub enum ReportLifecycleObservation {
    Live(LifecycleRead),
    Unavailable,
}

// formal: core — Project the persisted lifecycle fields into the proved report sort rule. | crate::report_lifecycle_rules::retained_status_sort
pub fn fallback_sort_key(row: &Row) -> &str {
    retained_status_sort(
        &row.status,
        row.lifecycle.as_ref().map(|state| RetainedLifecycle {
            authoritative: state.availability == UsageLifecycleAvailability::Authoritative,
            status: state.status.as_deref(),
            parked: state.parked_runtime_update,
        }),
    )
}

// formal: core — Use the proved owner and stored-state plan from the actual MongoDB observation. | crate::report_lifecycle_rules::row_lifecycle
pub fn apply_live_observation(row: &mut Row, observed: Option<&ReportLifecycleObservation>) {
    let observation = match observed {
        Some(ReportLifecycleObservation::Live(live)) => LiveObservation::Read(
            LiveStatus {
                owner: &live.owner,
                status: live.status,
                parked: live.parked,
            },
            live.operation,
        ),
        Some(ReportLifecycleObservation::Unavailable) => LiveObservation::Unavailable,
        None => LiveObservation::Absent,
    };
    let state = match row_lifecycle(&row.owner.subject, &row.status, observation) {
        RowLifecycle::Current {
            status,
            parked,
            purpose,
        } => {
            row.status = status.to_owned();
            UsageMetricLifecycle {
                availability: UsageLifecycleAvailability::Authoritative,
                status: Some(status.to_owned()),
                operation_purpose: purpose.map(str::to_owned),
                parked_runtime_update: Some(parked),
            }
        }
        RowLifecycle::Retired => UsageMetricLifecycle {
            availability: UsageLifecycleAvailability::Authoritative,
            status: Some("retired".into()),
            operation_purpose: None,
            parked_runtime_update: Some(false),
        },
        RowLifecycle::Unavailable => UsageMetricLifecycle::unavailable(),
    };
    row.lifecycle = Some(state);
}

impl ReportingStore {
    // formal: core — Use the existing timer and MongoDB read, keeping only the proved successful hydration reply. | crate::report_lifecycle_rules::hydration_reply
    pub async fn hydrate_report_lifecycles<Timer>(
        &self,
        rows: &mut [Row],
        start_read: impl FnOnce() -> Result<Timer>,
        quarantine_field: &str,
        decode_live: impl Fn(&Document) -> Option<LifecycleRead>,
    ) {
        if !hydration_has_rows(rows.len()) {
            return;
        }
        let timer = start_read();
        let sandboxes = match &timer {
            Ok(_) => {
                let ids: Vec<_> = rows.iter().map(|row| row.sandbox_id.as_str()).collect();
                let observed = tokio::time::timeout(
                    DB_DEADLINE,
                    self.load_report_lifecycles(&ids, quarantine_field, &decode_live),
                )
                .await;
                let sandboxes = hydration_reply(observed);
                if sandboxes.is_none() {
                    tracing::warn!(target: "cma::store::usage_reports::lifecycle", "usage report live lifecycle hydration unavailable");
                }
                sandboxes
            }
            Err(_) => None,
        };
        for row in rows {
            match &sandboxes {
                Some(sandboxes) => {
                    apply_live_observation(row, sandboxes.get(row.sandbox_id.as_str()))
                }
                None => row.lifecycle = Some(UsageMetricLifecycle::unavailable()),
            }
        }
    }

    // formal: core — Use the proved observation source for each raw MongoDB identity and quarantine marker. | crate::report_lifecycle_rules::hydration_source
    async fn load_report_lifecycles(
        &self,
        ids: &[&str],
        quarantine_field: &str,
        decode_live: &impl Fn(&Document) -> Option<LifecycleRead>,
    ) -> mongodb::error::Result<HashMap<String, ReportLifecycleObservation>> {
        let mut cursor = self
            .collection("sandboxes")
            .find(doc! {"_id": {"$in": ids}})
            .batch_size(lifecycle_batch_size(ids.len()))
            .max_time(DB_DEADLINE)
            .await?;
        let mut observed = HashMap::with_capacity(ids.len());
        while let Some(document) = cursor.try_next().await? {
            let source = hydration_source(
                document.get_str("_id").ok(),
                document.contains_key(quarantine_field),
            );
            let id = match source {
                Some(HydrationSource::Decode(id)) => id,
                Some(HydrationSource::Hold(id)) => {
                    observed.insert(id.to_owned(), ReportLifecycleObservation::Unavailable);
                    continue;
                }
                None => continue,
            };
            match decode_live(&document) {
                Some(live) => {
                    observed.insert(live.id.clone(), ReportLifecycleObservation::Live(live))
                }
                None => observed.insert(id.to_owned(), ReportLifecycleObservation::Unavailable),
            };
        }
        Ok(observed)
    }
}

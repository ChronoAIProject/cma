//! Single-observation live Sandbox lifecycle hydration and canonical status classification.
use super::{inventory::Inventory, *};
use futures_util::TryStreamExt;
use layer2_core::{
    sandbox::{runtime_update_parked, Sandbox},
    sandbox_metrics::{Row, UsageLifecycleAvailability, UsageMetricLifecycle},
};
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReportStatusClass {
    Known(&'static str),
    Unavailable,
}

impl ReportStatusClass {
    pub(crate) fn from_inventory(item: &Inventory) -> Self {
        if item.sandbox_quarantined {
            Self::Unavailable
        } else if let Some(sandbox) = item.authoritative_sandbox() {
            if runtime_update_parked(sandbox) {
                Self::Known("failed")
            } else {
                Self::Known(sandbox.status.name())
            }
        } else if item.state.status == "retired" {
            Self::Known("retired")
        } else {
            Self::Unavailable
        }
    }

    pub(crate) fn matches_filter(self, filter_status: &str) -> bool {
        matches!(self, Self::Known(status) if status == filter_status)
    }

    pub(crate) fn sort_key(self) -> &'static str {
        match self {
            Self::Known(status) => status,
            Self::Unavailable => "unavailable",
        }
    }

    pub(crate) fn fallback_sort_key(row: &Row) -> &str {
        match &row.lifecycle {
            Some(lifecycle) => match lifecycle.availability {
                UsageLifecycleAvailability::Unavailable => "unavailable",
                UsageLifecycleAvailability::Authoritative => {
                    if lifecycle.parked_runtime_update == Some(true) {
                        "failed"
                    } else {
                        lifecycle.status.as_deref().unwrap_or(&row.status)
                    }
                }
            },
            None => &row.status,
        }
    }
}

enum ObservedSandbox {
    Authoritative(Box<Sandbox>),
    Quarantined,
    Unreadable,
}

impl ReportingStore {
    pub(super) async fn hydrate_lifecycles(&self, rows: &mut [Row]) {
        if rows.is_empty() {
            return;
        }
        let Ok(_timer) = self.time_read("report_lifecycle") else {
            mark_all_unavailable(rows);
            return;
        };
        let ids: Vec<_> = rows.iter().map(|row| row.sandbox_id.as_str()).collect();
        let observed = tokio::time::timeout(DB_DEADLINE, self.load_live_sandboxes(&ids)).await;
        let Ok(Ok(sandboxes)) = observed else {
            tracing::warn!("usage report live lifecycle hydration unavailable");
            mark_all_unavailable(rows);
            return;
        };
        for row in rows {
            apply_live_observation(row, sandboxes.get(row.sandbox_id.as_str()));
        }
    }

    async fn load_live_sandboxes(
        &self,
        ids: &[&str],
    ) -> std::result::Result<HashMap<String, ObservedSandbox>, mongodb::error::Error> {
        let mut cursor = self
            .collection("sandboxes")
            .find(doc! {"_id": {"$in": ids}})
            .batch_size(u32::try_from(ids.len()).unwrap_or(200))
            .max_time(DB_DEADLINE)
            .await?;
        let mut observed = HashMap::with_capacity(ids.len());
        while let Some(doc) = cursor.try_next().await? {
            let Some(id) = doc.get_str("_id").ok().map(str::to_owned) else {
                continue;
            };
            if super::super::sandbox_quarantine::contains(&doc) {
                observed.insert(id, ObservedSandbox::Quarantined);
                continue;
            }
            match super::super::sandboxes::read_sandbox(&doc) {
                Ok(sandbox) => {
                    observed.insert(
                        sandbox.id.to_string(),
                        ObservedSandbox::Authoritative(Box::new(sandbox)),
                    );
                }
                Err(_) => {
                    observed.insert(id, ObservedSandbox::Unreadable);
                }
            }
        }
        Ok(observed)
    }
}

fn mark_all_unavailable(rows: &mut [Row]) {
    for row in rows {
        row.lifecycle = Some(UsageMetricLifecycle::unavailable());
    }
}

fn apply_live_observation(row: &mut Row, observed: Option<&ObservedSandbox>) {
    match observed {
        Some(ObservedSandbox::Authoritative(sandbox))
            if sandbox.owner.as_str() == row.owner.subject =>
        {
            let status = sandbox.status.name().to_string();
            row.status = status.clone();
            row.lifecycle = Some(UsageMetricLifecycle {
                availability: UsageLifecycleAvailability::Authoritative,
                status: Some(status),
                operation_purpose: sandbox.in_flight_operation().and_then(|op| {
                    use layer2_core::sandbox::lifecycle::MajorOpKind;
                    let purpose = match op.op_kind {
                        MajorOpKind::PauseSandbox => "pause",
                        MajorOpKind::ReviveSandbox => "revive",
                        MajorOpKind::UpdateSandboxImage => "image_rotation",
                        _ => return None,
                    };
                    Some(purpose.to_owned())
                }),
                parked_runtime_update: Some(runtime_update_parked(sandbox)),
            });
        }
        Some(ObservedSandbox::Authoritative(_))
        | Some(ObservedSandbox::Quarantined)
        | Some(ObservedSandbox::Unreadable) => {
            row.lifecycle = Some(UsageMetricLifecycle::unavailable());
        }
        None if row.status == "retired" => {
            row.lifecycle = Some(UsageMetricLifecycle {
                availability: UsageLifecycleAvailability::Authoritative,
                status: Some("retired".into()),
                operation_purpose: None,
                parked_runtime_update: Some(false),
            });
        }
        None => {
            row.lifecycle = Some(UsageMetricLifecycle::unavailable());
        }
    }
}

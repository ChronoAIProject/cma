//! Application inventory metadata for Usage report rows.

use crate::store::{
    sandbox_metric_rollups::LiveReading,
    usage_reports::inventory::{authoritative_sandbox, Inventory},
};
use cma_usage::{
    report_projection::RowMetadata,
    sandbox_metrics::{Report, Row},
};

pub(super) use cma_usage::report_projection::{add_summary, Accumulator};

// formal: core — Supply authoritative application metadata and route the original live reading into Usage's projection. | cma_usage::report_projection_rules::use_live_projection
pub(super) fn row(
    accumulator: &Accumulator,
    item: &Inventory,
    live: Option<&LiveReading>,
    report: &Report,
) -> Row {
    let sandbox = authoritative_sandbox(item);
    accumulator.row(
        &item.state,
        live,
        report,
        RowMetadata {
            status: sandbox
                .map(|sandbox| sandbox.status.name().to_string())
                .unwrap_or_else(|| item.state.status.clone()),
            runtime_version: sandbox
                .and_then(|sandbox| {
                    sandbox
                        .runtime
                        .as_ref()
                        .or(sandbox.lifecycle.suspended_runtime.as_deref())
                })
                .map(|runtime| runtime.runtime_version.clone()),
            agent_count: item.agent_count,
            last_activity_at: sandbox
                .and_then(|sandbox| layer2_core::seconds_from_rfc3339(&sandbox.last_activity_at)),
        },
    )
}

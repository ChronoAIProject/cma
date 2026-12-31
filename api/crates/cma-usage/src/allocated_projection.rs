//! Keep captured allocation facts moving independently of delivery.

use crate::{
    allocated_projection_rules::{
        projection_next_cursor, projection_page, projection_row, ProjectionPage,
    },
    allocated_stream_records::hash,
};
use cma_platform::now_rfc3339;
use cma_types::clock::seconds_from_rfc3339;
use futures_util::TryStreamExt;
use mongodb::{
    bson::{doc, Document},
    Collection,
};
use std::time::Duration;
use tokio::{sync::watch, time::MissedTickBehavior};

const LOG_TARGET: &str = "cma::store::sandbox_usage_export::worker";

#[async_trait::async_trait]
pub trait AllocatedProjectionSource: Send + Sync {
    type Error: Send;

    fn captures(&self) -> Collection<Document>;
    async fn baseline(&self, at: &str, limit: usize) -> Result<(), Self::Error>;
    async fn project(&self, capture: &str, now: u64) -> Result<bool, Self::Error>;
}

// formal: core — Tokio owns cancellation and pacing. Apply the page and cursor plan to each MongoDB pass. | allocated_projection_rules::projection_next_cursor
pub async fn run_allocated_projection(
    source: impl AllocatedProjectionSource,
    mut stop: watch::Receiver<bool>,
) {
    let mut ticks = tokio::time::interval(Duration::from_secs(15));
    ticks.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut after = String::new();
    loop {
        tokio::select! {
            _ = stop.changed() => break,
            _ = ticks.tick() => {
                tokio::select! {
                    _ = stop.changed() => break,
                    result = async {
                        let page = projection_page(&after);
                        if source.baseline(&now_rfc3339(), page.limit as usize).await.is_err() {
                            tracing::warn!(target: LOG_TARGET, "allocated usage inventory incomplete");
                        }
                        sweep(&source, page).await
                    } => {
                        if let Some(next) = projection_next_cursor(result) {
                            after = next;
                        } else {
                            tracing::error!(target: LOG_TARGET, "allocated usage projection unavailable");
                        }
                    }
                }
            }
        }
    }
}

enum SweepError {
    Unavailable,
    Corrupt,
}

// formal: core — Read the original MongoDB page and apply the next-cursor and warning rule to each decoded ID and projector result. | allocated_projection_rules::projection_row
async fn sweep(
    source: &impl AllocatedProjectionSource,
    page: ProjectionPage<'_>,
) -> Result<String, SweepError> {
    let mut cursor = source
        .captures()
        .find(doc! {"complete":page.complete,"_id":{"$gt":page.after}})
        .projection(doc! {"_id":1})
        .sort(doc! {"_id":1})
        .limit(i64::from(page.limit))
        .await
        .map_err(|_| SweepError::Unavailable)?;
    let mut next = String::new();
    let now = seconds_from_rfc3339(&now_rfc3339()).ok_or(SweepError::Corrupt)?;
    while let Some(row) = cursor
        .try_next()
        .await
        .map_err(|_| SweepError::Unavailable)?
    {
        let id = row.get_str("_id").map_err(|_| SweepError::Corrupt)?;
        let result = source.project(id, now).await;
        let row = projection_row(id, &result);
        next = row.after.to_owned();
        if row.held {
            tracing::warn!(target: LOG_TARGET, source_hash = %hash(next.as_bytes()), "allocated usage projection held");
        }
    }
    Ok(next)
}

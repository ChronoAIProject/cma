//! Per-process admission for buffered reads, independent of control mutations.
use std::{sync::Arc, time::Duration};

use axum::{
    body::to_bytes,
    extract::{MatchedPath, Request, State},
    http::header,
    middleware::Next,
    response::{IntoResponse, Response},
};
use layer1_public::rest::HttpProblem;
use layer2_core::platform::{ConcurrencySettings, DEFAULT_FILE_PREVIEW_CONCURRENCY};
use tokio::{
    sync::{OwnedSemaphorePermit, Semaphore},
    time::Instant,
};

mod lanes;
mod retained;
use lanes::Lane;

// Match the existing native-history byte ceiling. Two concurrent responses
// bound bulk payloads to 128 MiB per process. Independent two-slot fixed-shape
// Agent observations (64 KiB) and report descriptors (1 MiB) add 2.125 MiB.
// One observation stays reserved. The other 64 KiB can serve one observation
// or eight previews, including worst-case escaped paths and Base64 overhead.
// The optional frame policy keeps admission charged after body EOF while bytes remain retained.
// Store/provider working memory and total RSS require separate qualification.
const CONCURRENT_READS: usize = 2;
const PREVIEW_BYTES: usize = 8 * 1024;
const OBSERVATION_WEIGHT: usize = (64 * 1024) / PREVIEW_BYTES;
const BULK_ADMISSION_WAIT: Duration = Duration::from_secs(2);
const RESPONSE_BYTES: usize = 64 * 1024 * 1024;
const METADATA_BYTES: usize = 256 * 1024;
const READ_TIMEOUT: Duration = Duration::from_secs(120);

pub(crate) struct ReadBudget {
    concurrency: Option<tokio::sync::watch::Receiver<(u64, ConcurrencySettings)>>,
    retain_frames: bool,
    policy: Option<Arc<cma_runtime_policy::SnapshotCell>>,
    slots: Arc<Semaphore>,
    bulk_waiters: Semaphore,
    observations: Arc<Semaphore>,
    reserved_observation: Arc<Semaphore>,
    reports: Arc<Semaphore>,
    response_bytes: usize,
    timeout: Duration,
}

impl ReadBudget {
    pub(crate) fn new(retain_frames: bool) -> Arc<Self> {
        Arc::new(Self {
            concurrency: None,
            retain_frames,
            policy: None,
            slots: Arc::new(Semaphore::new(CONCURRENT_READS)),
            bulk_waiters: Semaphore::new(CONCURRENT_READS),
            observations: Arc::new(Semaphore::new(OBSERVATION_WEIGHT)),
            reserved_observation: Arc::new(Semaphore::new(1)),
            reports: Arc::new(Semaphore::new(2)),
            response_bytes: RESPONSE_BYTES,
            timeout: READ_TIMEOUT,
        })
    }

    pub(crate) fn with_policy(
        mut self: Arc<Self>,
        policy: Arc<cma_runtime_policy::SnapshotCell>,
    ) -> Arc<Self> {
        Arc::get_mut(&mut self)
            .expect("configure before sharing")
            .policy = Some(policy);
        self
    }

    pub(crate) fn with_concurrency(
        mut self: Arc<Self>,
        settings: tokio::sync::watch::Receiver<(u64, ConcurrencySettings)>,
    ) -> Arc<Self> {
        Arc::get_mut(&mut self)
            .expect("configure before sharing")
            .concurrency = Some(settings);
        self
    }

    async fn preview_permit(&self) -> Option<OwnedSemaphorePermit> {
        let Some(mut settings) = self.concurrency.clone() else {
            return self.observations.clone().acquire_owned().await.ok();
        };
        loop {
            let limit = settings
                .borrow_and_update()
                .1
                .file_preview_concurrency
                .unwrap_or(DEFAULT_FILE_PREVIEW_CONCURRENCY);
            // Acquire the unused headroom together with one preview, then keep
            // only the preview. A lower limit never revokes existing reads.
            let required = 1 + OBSERVATION_WEIGHT - usize::from(limit).clamp(1, OBSERVATION_WEIGHT);
            tokio::select! {
                biased;
                Ok(()) = settings.changed() => continue,
                permit = self.observations.clone().acquire_many_owned(required as u32) => {
                    return permit.ok()?.split(1);
                }
            }
        }
    }

    async fn acquire(
        &self,
        lane: Lane,
        deadline: Instant,
        preview: bool,
    ) -> Option<OwnedSemaphorePermit> {
        let wait_until = deadline.min(Instant::now() + BULK_ADMISSION_WAIT);
        if preview {
            // The relay bounds outstanding file calls. No response memory,
            // downstream operation or rate-limit charge is held while queued.
            return tokio::time::timeout_at(wait_until, self.preview_permit())
                .await
                .ok()?;
        }
        let slots = match lane {
            Lane::Observation => {
                return self
                    .reserved_observation
                    .clone()
                    .try_acquire_owned()
                    .or_else(|_| {
                        self.observations
                            .clone()
                            .try_acquire_many_owned(OBSERVATION_WEIGHT as u32)
                    })
                    .ok()
            }
            Lane::Bulk => &self.slots,
            Lane::Report => &self.reports,
        };
        match slots.clone().try_acquire_owned() {
            Ok(permit) => Some(permit),
            Err(_) if lane == Lane::Bulk => {
                // Waiters hold no response buffer and do not enter the handler.
                let _waiter = self.bulk_waiters.try_acquire().ok()?;
                tokio::time::timeout_at(wait_until, slots.clone().acquire_owned())
                    .await
                    .ok()?
                    .ok()
            }
            Err(_) => None,
        }
    }
}

pub(crate) async fn enforce(
    State(budget): State<Arc<ReadBudget>>,
    mut request: Request,
    next: Next,
) -> Response {
    let Some(lane) = lanes::classify(&request) else {
        return next.run(request).await;
    };
    let retain_frames = budget
        .policy
        .as_deref()
        .map_or(budget.retain_frames, |policy| {
            crate::runtime_policy::enabled(
                policy,
                cma_runtime_policy::RuntimeSwitchKey::ReadFrameBudget,
            )
        });
    let deadline = Instant::now() + budget.timeout.min(lane.timeout());
    let path = request
        .extensions()
        .get::<MatchedPath>()
        .map(MatchedPath::as_str);
    let preview = (path == Some(lanes::FILE_CONTENT))
        .then(|| lanes::small_file_read(request.uri()))
        .flatten();
    let Some(permit) = budget.acquire(lane, deadline, preview.is_some()).await else {
        use std::sync::atomic::{AtomicU64, Ordering};
        static REFUSALS: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];
        let refused = REFUSALS[lane as usize]
            .fetch_add(1, Ordering::Relaxed)
            .wrapping_add(1);
        if refused.is_power_of_two() {
            tracing::warn!(
                guard = "buffered_reads",
                lane = lane.name(),
                refused,
                "shared read capacity is busy"
            );
        }
        let mut response = private(HttpProblem::BufferedReadCapacityExhausted.into_response());
        response
            .headers_mut()
            .insert(header::RETRY_AFTER, lane.retry_after().parse().unwrap());
        return response;
    };
    let metadata = matches!(
        path,
        Some("/api/v1/agents/{id}/artifacts" | "/api/v1/agents/{id}/artifacts/{artifact_id}")
    );
    let byte_limit = if let Some(preview) = preview {
        request.extensions_mut().insert(preview);
        budget.response_bytes.min(PREVIEW_BYTES)
    } else if metadata {
        budget.response_bytes.min(METADATA_BYTES)
    } else {
        budget.response_bytes
    };
    let byte_limit = byte_limit.min(lane.bytes());
    // Refuse before running downstream rate-limit/activity/store/provider I/O.
    // Buffer fully before releasing any bytes, including chunked bodies with
    // misleading or absent Content-Length. Dropped requests release the slot.
    let result = tokio::time::timeout_at(deadline, async {
        let response = next.run(request).await;
        let (parts, body) = response.into_parts();
        let bytes = to_bytes(body, byte_limit).await?;
        Ok::<_, axum::Error>((parts, bytes))
    })
    .await;
    let Ok(Ok((parts, bytes))) = result else {
        return private(HttpProblem::RequestBudgetUnavailable.into_response());
    };
    let body = retained::body(bytes, permit, retain_frames);
    Response::from_parts(parts, body)
}

fn private(mut response: Response) -> Response {
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
    response
        .headers_mut()
        .append(header::LINK, crate::REST_LINKS.clone());
    response
}

#[cfg(test)]
mod tests;

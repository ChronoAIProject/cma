//! Per-process admission for buffered reads, independent of control mutations.
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{
    body::to_bytes,
    extract::{MatchedPath, Request, State},
    http::header,
    middleware::Next,
    response::{IntoResponse, Response},
};
use layer1_public::rest::HttpProblem;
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
// With N replicas each lane admits at most 2N reads; capacity is not pooled.
// A bounded file may borrow one idle observation slot at bulk saturation.
// The optional frame policy keeps admission charged after body EOF while bytes remain retained.
// Store/provider working memory and total RSS require separate qualification.
const CONCURRENT_READS: usize = 2;
const OBSERVATION_SLOTS: usize = 2;
const BULK_ADMISSION_WAIT: Duration = Duration::from_secs(2);
const RESPONSE_BYTES: usize = 64 * 1024 * 1024;
const METADATA_BYTES: usize = 256 * 1024;
const READ_TIMEOUT: Duration = Duration::from_secs(120);

pub(crate) struct ReadBudget {
    retain_frames: bool,
    policy: Option<Arc<cma_runtime_policy::SnapshotCell>>,
    slots: Arc<Semaphore>,
    bulk_waiters: Semaphore,
    observations: Arc<Semaphore>,
    observation_admission: Mutex<()>,
    reports: Arc<Semaphore>,
    response_bytes: usize,
    timeout: Duration,
}

impl ReadBudget {
    pub(crate) fn new(retain_frames: bool) -> Arc<Self> {
        Arc::new(Self {
            retain_frames,
            policy: None,
            slots: Arc::new(Semaphore::new(CONCURRENT_READS)),
            bulk_waiters: Semaphore::new(CONCURRENT_READS),
            observations: Arc::new(Semaphore::new(OBSERVATION_SLOTS)),
            observation_admission: Mutex::default(),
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

    fn try_observation(&self, require_idle: bool) -> Option<OwnedSemaphorePermit> {
        // Reserve one slot without ever taking it away from a simultaneous observation.
        let _admission = self.observation_admission.lock().unwrap();
        if require_idle && self.observations.available_permits() != OBSERVATION_SLOTS {
            return None;
        }
        self.observations.clone().try_acquire_owned().ok()
    }

    async fn acquire(
        &self,
        lane: Lane,
        deadline: Instant,
        file_uri: Option<&axum::http::Uri>,
    ) -> Option<(OwnedSemaphorePermit, Lane)> {
        let slots = match lane {
            Lane::Observation => return self.try_observation(false).map(|permit| (permit, lane)),
            Lane::Bulk => &self.slots,
            Lane::Report => &self.reports,
        };
        match slots.clone().try_acquire_owned() {
            Ok(permit) => Some((permit, lane)),
            Err(_) if lane == Lane::Bulk => {
                if file_uri.is_some_and(lanes::small_file_read) {
                    if let Some(permit) = self.try_observation(true) {
                        return Some((permit, Lane::Observation));
                    }
                }
                // Waiters hold no response buffer and do not enter the handler.
                let _waiter = self.bulk_waiters.try_acquire().ok()?;
                tokio::time::timeout_at(
                    deadline.min(Instant::now() + BULK_ADMISSION_WAIT),
                    slots.clone().acquire_owned(),
                )
                .await
                .ok()?
                .ok()
                .map(|permit| (permit, lane))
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
    let file_uri = (path == Some(lanes::FILE_CONTENT)).then(|| request.uri());
    let Some((permit, admitted_lane)) = budget.acquire(lane, deadline, file_uri).await else {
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
    if file_uri.is_some() && admitted_lane == Lane::Observation {
        request
            .extensions_mut()
            .insert(layer1_public::rest::BorrowedFileReadSlot);
    }
    let byte_limit = if metadata {
        budget.response_bytes.min(METADATA_BYTES)
    } else {
        budget.response_bytes
    };
    let byte_limit = byte_limit.min(admitted_lane.bytes());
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

//! Per-process admission for buffered reads, independent of control mutations.
use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};

use axum::{
    body::{to_bytes, HttpBody},
    extract::{MatchedPath, Request, State},
    http::header,
    middleware::Next,
    response::{IntoResponse, Response},
};
use layer1_public::rest::{ConversationBytes, HttpProblem};
use layer2_core::platform::{
    ConcurrencySettings, DEFAULT_FILE_PREVIEW_CONCURRENCY, DEFAULT_ORDINARY_RELAY_REQUESTS,
};
use tokio::{
    sync::{OwnedSemaphorePermit, Semaphore},
    time::Instant,
};

mod lanes;
mod retained;
use lanes::Lane;

// Downloads reserve their worst case (2 x 64 MiB). Conversation JSON has
// separate bounds for store work and buffered bytes, so a held download
// cannot stop a poll. Store/provider working memory is outside this limit.
const CONCURRENT_READS: usize = 2;
pub(crate) const REPORTS: usize = 32; // 32 x 64 KiB = two 1 MiB descriptors.
const PREVIEWS: usize = DEFAULT_FILE_PREVIEW_CONCURRENCY as usize;
pub(crate) const OBSERVATIONS: usize = 16; // 16 x 64 KiB

// Large replies still share the byte ceiling before encoding.
const CONVERSATION_READS: usize = 100;
const ADMISSION_WAIT: Duration = Duration::from_secs(2);
const RESPONSE_BYTES: usize = 64 * 1024 * 1024;
const CONVERSATION_BYTES: usize = 2 * RESPONSE_BYTES;
const MIN_CONVERSATION_CHARGE: usize = ConversationBytes::INLINE;
const METADATA_BYTES: usize = 256 * 1024;
const READ_TIMEOUT: Duration = Duration::from_secs(120);

pub(crate) struct ReadBudget {
    concurrency: Option<tokio::sync::watch::Receiver<(u64, ConcurrencySettings)>>,
    retain_frames: bool,
    policy: Option<Arc<cma_runtime_policy::SnapshotCell>>,
    slots: Arc<Semaphore>,
    bulk_waiters: Semaphore,
    bulk_progress: AtomicUsize,
    previews: Arc<Semaphore>,
    preview_progress: AtomicUsize,
    metadata: Arc<Semaphore>,
    observations: Arc<Semaphore>,
    conversations: Arc<Semaphore>,
    conversation_bytes: Arc<Semaphore>,
    interactive_waiters: Semaphore,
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
            bulk_waiters: Semaphore::new(usize::from(DEFAULT_ORDINARY_RELAY_REQUESTS) / 2),
            bulk_progress: AtomicUsize::new(0),
            previews: Arc::new(Semaphore::new(PREVIEWS)),
            preview_progress: AtomicUsize::new(0),
            metadata: Arc::new(Semaphore::new(OBSERVATIONS)),
            observations: Arc::new(Semaphore::new(OBSERVATIONS)),
            conversations: Arc::new(Semaphore::new(CONVERSATION_READS)),
            conversation_bytes: Arc::new(Semaphore::new(CONVERSATION_BYTES)),
            interactive_waiters: Semaphore::new(usize::from(DEFAULT_ORDINARY_RELAY_REQUESTS)),
            reports: Arc::new(Semaphore::new(REPORTS)),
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
            return self.previews.clone().acquire_owned().await.ok();
        };
        loop {
            let limit = settings
                .borrow_and_update()
                .1
                .file_preview_concurrency
                .unwrap_or(DEFAULT_FILE_PREVIEW_CONCURRENCY);
            // Acquire the unused headroom together with one preview, then keep
            // only the preview. A lower limit never revokes existing reads.
            let required = 1 + PREVIEWS - usize::from(limit).clamp(1, PREVIEWS);
            tokio::select! {
                biased;
                // Cancelling an acquire loses its place in the semaphore queue.
                Ok(_) = settings.wait_for(|(_, current)| {
                    current.file_preview_concurrency.unwrap_or(DEFAULT_FILE_PREVIEW_CONCURRENCY) != limit
                }) => continue,
                permit = self.previews.clone().acquire_many_owned(required as u32) => {
                    return permit.ok()?.split(1);
                }
            }
        }
    }

    // Preserve FIFO position while the same queue advances. Give up when
    // clients hold every frame or the overall transfer deadline expires.
    async fn wait_for_transfer(
        next: impl std::future::Future<Output = Option<OwnedSemaphorePermit>>,
        progress: &AtomicUsize,
        deadline: Instant,
        stall: Duration,
    ) -> Option<OwnedSemaphorePermit> {
        let until = deadline.min(Instant::now() + Duration::from_secs(15));
        tokio::pin!(next);
        loop {
            let observed = progress.load(Ordering::Relaxed);
            let check = until.min(Instant::now() + stall);
            if let Ok(permit) = tokio::time::timeout_at(check, &mut next).await {
                let permit = permit?;
                progress.fetch_add(1, Ordering::Relaxed);
                return Some(permit);
            }
            if check == until || progress.load(Ordering::Relaxed) == observed {
                return None;
            }
        }
    }

    async fn acquire(
        &self,
        lane: Lane,
        deadline: Instant,
        preview: bool,
    ) -> Option<OwnedSemaphorePermit> {
        let wait_until = deadline.min(Instant::now() + ADMISSION_WAIT);
        if preview {
            // The relay bounds outstanding file calls. No response memory,
            // downstream operation or rate-limit charge is held while queued.
            return Self::wait_for_transfer(
                self.preview_permit(),
                &self.preview_progress,
                deadline,
                Duration::from_secs(4),
            )
            .await;
        }
        let (slots, waiters) = match lane {
            Lane::Observation => (&self.observations, &self.interactive_waiters),
            Lane::Conversation => (&self.conversations, &self.interactive_waiters),
            Lane::Metadata => (&self.metadata, &self.interactive_waiters),
            Lane::Bulk => (&self.slots, &self.bulk_waiters),
            Lane::Report => (&self.reports, &self.interactive_waiters),
        };
        if let Ok(permit) = slots.clone().try_acquire_owned() {
            return Some(permit);
        }
        // Waiters hold no response buffer and do not enter the handler.
        let _waiter = waiters.try_acquire().ok()?;
        if lane == Lane::Bulk {
            return Self::wait_for_transfer(
                async { slots.clone().acquire_owned().await.ok() },
                &self.bulk_progress,
                deadline,
                ADMISSION_WAIT,
            )
            .await;
        }
        tokio::time::timeout_at(wait_until, slots.clone().acquire_owned())
            .await
            .ok()?
            .ok()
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
        return busy(lane);
    };
    let reservation = if matches!(lane, Lane::Conversation | Lane::Metadata) {
        // Refuse a full transport budget before downstream rate limits or I/O.
        let Ok(bytes) = budget
            .conversation_bytes
            .clone()
            .try_acquire_many_owned(MIN_CONVERSATION_CHARGE as u32)
        else {
            return busy(lane);
        };
        Some(bytes)
    } else {
        None
    };
    let metadata = matches!(
        path,
        Some("/api/v1/agents/{id}/artifacts" | "/api/v1/agents/{id}/artifacts/{artifact_id}")
    );
    let byte_limit = if let Some((preview, limit)) = preview {
        request.extensions_mut().insert(preview);
        budget.response_bytes.min(limit)
    } else if metadata {
        budget.response_bytes.min(METADATA_BYTES)
    } else {
        budget.response_bytes
    };
    let byte_limit = byte_limit.min(lane.bytes());
    let Ok(response) = tokio::time::timeout_at(deadline, next.run(request)).await else {
        return private(HttpProblem::RequestBudgetUnavailable.into_response());
    };
    let (mut parts, body) = response.into_parts();
    let (permit, byte_limit) = if let Some(mut bytes) = reservation {
        // Charge before encoding large JSON. Unknown streams reserve the
        // full response and to_bytes enforces the charge even for false hints.
        let limit = if let Some(ConversationBytes(length)) = parts.extensions.remove() {
            if length > byte_limit {
                return private(HttpProblem::RequestBudgetUnavailable.into_response());
            }
            length
        } else {
            body.size_hint()
                .upper()
                .unwrap_or(u64::MAX)
                .min(byte_limit as u64) as usize
        };
        if limit > MIN_CONVERSATION_CHARGE {
            let extra = limit - MIN_CONVERSATION_CHARGE;
            let Ok(added) = budget
                .conversation_bytes
                .clone()
                .try_acquire_many_owned(extra as u32)
            else {
                return busy(lane);
            };
            bytes.merge(added);
        }
        drop(permit);
        (bytes, limit)
    } else if lane == Lane::Report {
        let limit = body
            .size_hint()
            .upper()
            .unwrap_or(u64::MAX)
            .min(byte_limit as u64) as usize;
        let mut permit = permit;
        let extra = limit.div_ceil(MIN_CONVERSATION_CHARGE).saturating_sub(1);
        if extra > 0 {
            let Ok(added) = budget.reports.clone().try_acquire_many_owned(extra as u32) else {
                return busy(lane);
            };
            permit.merge(added);
        }
        (permit, limit)
    } else {
        (permit, byte_limit)
    };
    let Ok(Ok(bytes)) = tokio::time::timeout_at(deadline, to_bytes(body, byte_limit)).await else {
        return private(HttpProblem::RequestBudgetUnavailable.into_response());
    };
    let body = retained::body(bytes, permit, retain_frames);
    Response::from_parts(parts, body)
}

fn busy(lane: Lane) -> Response {
    use std::sync::atomic::{AtomicU64, Ordering};
    static REFUSALS: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];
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
    response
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

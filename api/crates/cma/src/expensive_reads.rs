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

mod to_cma_api_rest;
pub(crate) use to_cma_api_rest::enforce;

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
    progress: [AtomicUsize; 5],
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
            progress: [const { AtomicUsize::new(0) }; 5],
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
        crate::concurrency::acquire(&self.previews, PREVIEWS, self.concurrency.clone(), |s| {
            s.file_preview_concurrency
        })
        .await
    }

    // Preserve FIFO position while the same queue advances. Give up when
    // clients hold every frame or the overall transfer deadline expires.
    async fn wait_for_read(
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
        if preview {
            // The relay bounds outstanding file calls. No response memory,
            // downstream operation or rate-limit charge is held while queued.
            return Self::wait_for_read(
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
        Self::wait_for_read(
            async { slots.clone().acquire_owned().await.ok() },
            &self.progress[lane as usize],
            deadline,
            ADMISSION_WAIT,
        )
        .await
    }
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

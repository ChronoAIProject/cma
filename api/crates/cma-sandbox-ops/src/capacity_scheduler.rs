//! Retry already-admitted capacity work without deriving authority from discovery.
use std::{collections::VecDeque, sync::Arc, time::SystemTime};

use futures_util::{stream, StreamExt};
use layer2_core::sandbox::agent_capacity_recovery::{ports::RecoveryError, state::RecoveryRequest};
use tokio::sync::Mutex;

use crate::capacity_scheduler_rules::{
    capacity_recovery_claims, capacity_recovery_counts, capacity_recovery_lane,
    capacity_recovery_page, capacity_sweep_action, CapacitySweepAction, RecoveryLane,
    CAPACITY_CLAIMS_PER_SWEEP,
};

pub struct RecoveryPage<C> {
    pub requests: Vec<RecoveryRequest>,
    pub next: Option<C>,
}

/// A discovery port returns only already-admitted requests. Running one still
/// requires the existing durable claim and fencing checks.
#[async_trait::async_trait]
pub trait AcceptedRecovery<C>: Send + Sync {
    async fn installed(&self) -> Result<bool, RecoveryError>;
    async fn discover(
        &self,
        lane: RecoveryLane,
        after: Option<&C>,
        now: &str,
    ) -> Result<RecoveryPage<C>, RecoveryError>;
    async fn run(&self, request: &RecoveryRequest) -> Result<bool, RecoveryError>;
}

struct DiscoveryState<C> {
    installed: bool,
    cursors: [Option<C>; 2],
    expired_next: bool,
    queued: VecDeque<RecoveryRequest>,
}

pub struct CapacityRecoverySweep<C> {
    work: Arc<dyn AcceptedRecovery<C>>,
    state: Mutex<DiscoveryState<C>>,
}

impl<C: Send + Sync> CapacityRecoverySweep<C> {
    // formal: blocked — Initialize Tokio Mutex and the empty scheduler queue while retaining the supplied accepted-work port | capacity_scheduler::restart_rediscovers_exact_original_requests_without_new_admission
    pub fn new(work: Arc<dyn AcceptedRecovery<C>>) -> Self {
        Self {
            work,
            state: Mutex::new(DiscoveryState {
                installed: false,
                cursors: [None, None],
                expired_next: false,
                queued: VecDeque::new(),
            }),
        }
    }

    /// Local queue/cursors are disposable hints. Restart begins both durable
    /// sweeps again; only the exact accepted publication can grant a claim.
    // formal: blocked — Async discovery and accepted-work ports, Mutex, collection and concurrent drain; proved selection, bounds and outcome accounting drive the existing effect order | capacity_scheduler::failed_discovery_does_not_starve_the_other_lane
    pub async fn run_due(&self, now: SystemTime) -> Result<usize, RecoveryError> {
        // Also enforce the global bound if a caller overlaps scheduler sweeps.
        let Ok(mut state) = self.state.try_lock() else {
            return Ok(0);
        };
        // Before the explicit additive migration, do no hinted query and no
        // startup DDL. A positive existence hint grants no execution authority;
        // all record/schema/receipt checks remain in discovery and claim.
        if !state.installed {
            state.installed = self.work.installed().await?;
        }
        match capacity_sweep_action(state.installed, state.queued.len()) {
            CapacitySweepAction::WaitForSchema => return Ok(0),
            CapacitySweepAction::Drain => (),
            CapacitySweepAction::Discover => {
                let (lane, index, expired_next) = capacity_recovery_lane(state.expired_next);
                state.expired_next = expired_next;
                let page = self
                    .work
                    .discover(
                        lane,
                        state.cursors[index].as_ref(),
                        &layer2_core::rfc3339_at(now),
                    )
                    .await?;
                if !capacity_recovery_page(page.requests.len()) {
                    return Err(RecoveryError::InvalidEvidence);
                }
                for request in &page.requests {
                    request.validate()?;
                }
                state.cursors[index] = page.next;
                state.queued = page.requests.into();
            }
        }
        // At most two claims per scheduler turn; one slow Agent cannot create
        // unbounded tasks, consume a whole page of leases, or trigger replay.
        let count = capacity_recovery_claims(state.queued.len());
        let batch: Vec<_> = state.queued.drain(..count).collect();
        let work = Arc::clone(&self.work);
        let mut attempts = stream::iter(batch)
            .map(move |request| {
                let work = Arc::clone(&work);
                async move { work.run(&request).await }
            })
            .buffer_unordered(CAPACITY_CLAIMS_PER_SWEEP);
        let mut completed = 0;
        let mut refused = 0;
        while let Some(result) = attempts.next().await {
            let (finished, rejected) = capacity_recovery_counts(result.map_err(|_| ()));
            completed += finished;
            refused += rejected;
        }
        if count > 0 {
            tracing::debug!(
                attempted = count,
                completed,
                refused,
                "Accepted capacity recovery sweep completed"
            );
        }
        Ok(completed)
    }
}

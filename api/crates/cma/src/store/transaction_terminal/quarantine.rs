//! Bounded session quarantine and isolated-client epoch rotation for
//! deadline-bounded MongoDB transactions.
use std::future::Future;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use mongodb::bson::{Document, Timestamp};
use mongodb::options::ClientOptions;
use mongodb::{Client, ClientSession};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tracing::Instrument as _;

use crate::store::agent_ownership::admission::MemberPermit;
use crate::store::member_write_diagnostics::CommandTiming;

use super::isolated_pool::{IsolatedClientEpoch, IsolatedClientPool};
use super::quarantine_metrics::{CleanupTaskGuard, QuarantineMetrics, RetainedSession};
use super::{
    kill_session, track_cleanup, AdmittedScope, AdmittedTransaction, ADMITTED_SESSION,
    KILL_DEADLINE,
};

/// Default upper bound on concurrently active quarantined sessions and
/// in-flight background `killSessions` cleanup tasks per store.
pub(crate) const DEFAULT_QUARANTINE_CAPACITY: usize = 64;

/// Returned immediately when all active transaction cleanup slots are genuinely busy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct QuarantineCapacityExhausted;

tokio::task_local! {
    static QUARANTINED_SESSION: Document;
}

pub(super) fn session_is_quarantined(session: &Document) -> bool {
    QUARANTINED_SESSION
        .try_with(|id| id == session)
        .unwrap_or(false)
}

#[cfg(test)]
pub(crate) type KillHook = Arc<
    dyn Fn(Client, Document) -> futures_util::future::BoxFuture<'static, mongodb::error::Result<()>>
        + Send
        + Sync,
>;

/// Bounded cleanup-capacity and isolated-client authority shared across a
/// store's deadline-bounded transactions.
///
/// Reserves one [`CleanupSlot`] immediately before starting each transaction
/// (failing immediately with [`QuarantineCapacityExhausted`] when all slots
/// are genuinely busy) and runs transactions on an isolated `mongodb::Client`
/// epoch rotated on any ambiguous `killSessions` outcome, reclaiming capacity
/// immediately once the affected `lsid` is isolated behind the retired client.
pub(crate) struct QuarantineCapacity {
    capacity: usize,
    kill_deadline: Duration,
    slots: Arc<Semaphore>,
    pool: IsolatedClientPool,
    metrics: Arc<QuarantineMetrics>,
    #[cfg(test)]
    kill_hook: Option<KillHook>,
}

impl QuarantineCapacity {
    pub(crate) fn with_options(options: ClientOptions) -> Self {
        Self::new_with_pool(
            DEFAULT_QUARANTINE_CAPACITY,
            KILL_DEADLINE,
            IsolatedClientPool::from_options(options),
        )
    }

    pub(crate) fn with_fallback_client(client: Client) -> Self {
        Self::new_with_pool(
            DEFAULT_QUARANTINE_CAPACITY,
            KILL_DEADLINE,
            IsolatedClientPool::fallback(client),
        )
    }

    fn new_with_pool(capacity: usize, kill_deadline: Duration, pool: IsolatedClientPool) -> Self {
        assert!(capacity > 0, "quarantine capacity must be non-zero");
        #[cfg(test)]
        let metrics = {
            pool.track_retired_clients();
            QuarantineMetrics::tracking_peaks()
        };
        #[cfg(not(test))]
        let metrics = QuarantineMetrics::default();
        Self {
            capacity,
            kill_deadline,
            slots: Arc::new(Semaphore::new(capacity)),
            pool,
            metrics: Arc::new(metrics),
            #[cfg(test)]
            kill_hook: None,
        }
    }

    #[cfg(test)]
    pub(crate) fn for_test_with_options(
        capacity: usize,
        kill_deadline: Duration,
        options: ClientOptions,
    ) -> Self {
        Self::new_with_pool(
            capacity,
            kill_deadline,
            IsolatedClientPool::from_options(options),
        )
    }

    #[cfg(test)]
    pub(crate) fn with_kill_hook_for_test(mut self, hook: KillHook) -> Self {
        self.kill_hook = Some(hook);
        self
    }

    /// Immediately reserve an active cleanup slot without waiting. Fails with
    /// [`QuarantineCapacityExhausted`] when all slots are genuinely busy.
    pub(crate) fn try_reserve(
        self: &Arc<Self>,
    ) -> Result<CleanupSlot, QuarantineCapacityExhausted> {
        let permit = Arc::clone(&self.slots)
            .try_acquire_owned()
            .map_err(|_| QuarantineCapacityExhausted)?;
        Ok(CleanupSlot {
            permit,
            capacity: Arc::clone(self),
        })
    }

    /// Check out the current active isolated driver client epoch.
    pub(crate) fn checkout_client(&self) -> mongodb::error::Result<Arc<IsolatedClientEpoch>> {
        self.pool.checkout()
    }

    pub(crate) fn is_saturated(&self) -> bool {
        self.slots.available_permits() == 0
    }

    pub(crate) fn retained_sessions(&self) -> usize {
        self.metrics.active_retained_sessions.load(Ordering::SeqCst)
    }

    pub(crate) fn active_cleanup_tasks(&self) -> usize {
        self.metrics.active_cleanup_tasks.load(Ordering::SeqCst)
    }

    #[cfg(test)]
    pub(crate) fn peak_retained_sessions(&self) -> usize {
        self.metrics
            .peak_retained_sessions()
            .expect("quarantine peak tracking must be enabled in tests")
    }

    #[cfg(test)]
    pub(crate) fn peak_cleanup_tasks(&self) -> usize {
        self.metrics
            .peak_cleanup_tasks()
            .expect("quarantine peak tracking must be enabled in tests")
    }

    #[cfg(test)]
    pub(crate) fn available_slots(&self) -> usize {
        self.slots.available_permits()
    }

    #[cfg(test)]
    pub(crate) fn current_epoch(&self) -> Option<u64> {
        self.pool.current_epoch()
    }

    #[cfg(test)]
    pub(crate) fn epoch_rotations(&self) -> usize {
        self.pool.rotations()
    }

    #[cfg(test)]
    pub(crate) fn retired_clients(&self) -> usize {
        self.pool
            .retired_clients()
            .expect("retired client tracking must be enabled in tests")
    }

    #[cfg(test)]
    pub(crate) fn uses_isolated_clients(&self) -> bool {
        self.pool.uses_isolated_clients()
    }

    async fn run_kill(&self, client: &Client, lsid: &Document) -> mongodb::error::Result<()> {
        #[cfg(test)]
        if let Some(hook) = &self.kill_hook {
            return hook(client.clone(), lsid.clone()).await;
        }
        kill_session(client, lsid).await
    }
}

/// Pre-reserved active cleanup slot held through transaction completion or
/// until a single `killSessions` attempt settles (and isolates any ambiguous
/// `lsid` behind a retired client epoch).
pub(crate) struct CleanupSlot {
    permit: OwnedSemaphorePermit,
    capacity: Arc<QuarantineCapacity>,
}

/// Task-local scope marking a session's cleanup as owned by its paired
/// [`QuarantinedSession`], suppressing duplicate per-command `KillOnDrop`
/// guards in `commit_guarded`, `abort_guarded`, and `abort_with_acknowledgment`.
pub(crate) struct QuarantineScope {
    session_id: Document,
    admitted: Option<AdmittedScope>,
}

impl QuarantineScope {
    #[inline(never)]
    pub(crate) fn run<T>(self, attempt: impl Future<Output = T>) -> impl Future<Output = T> {
        run_quarantined_boxed(self, Box::pin(attempt))
    }
}

async fn run_quarantined_boxed<T>(
    scope: QuarantineScope,
    attempt: std::pin::Pin<Box<impl Future<Output = T>>>,
) -> T {
    match scope.admitted {
        Some(admitted) => {
            ADMITTED_SESSION
                .scope(
                    admitted,
                    QUARANTINED_SESSION.scope(scope.session_id, attempt),
                )
                .await
        }
        None => QUARANTINED_SESSION.scope(scope.session_id, attempt).await,
    }
}

/// Single cleanup owner for a deadline-bounded MongoDB transaction session.
///
/// Owns the `ClientSession`, its [`IsolatedClientEpoch`], its pre-reserved
/// [`CleanupSlot`], and any admitted `MemberPermit`s so at most one
/// `killSessions` command is ever scheduled. On definitive safe acknowledgment
/// the session returns to its isolated client's pool; on ambiguous or timed-out
/// cleanup the entire isolated client epoch is retired and replaced before
/// reclaiming the admission slot immediately.
pub(crate) struct QuarantinedSession {
    // Field drop order is load-bearing: drop ClientSession before dropping the
    // epoch handle so a retired epoch only initiates shutdown once its active
    // sessions have exited.
    session: Option<ClientSession>,
    epoch: Option<Arc<IsolatedClientEpoch>>,
    slot: Option<CleanupSlot>,
    permits: Vec<MemberPermit>,
    armed: bool,
}

impl QuarantinedSession {
    pub(crate) fn new(
        session: ClientSession,
        epoch: Arc<IsolatedClientEpoch>,
        slot: CleanupSlot,
    ) -> (Self, QuarantineScope) {
        Self::with_admission(session, epoch, slot, None)
    }

    pub(crate) fn with_admission(
        session: ClientSession,
        epoch: Arc<IsolatedClientEpoch>,
        slot: CleanupSlot,
        admission: Option<AdmittedTransaction>,
    ) -> (Self, QuarantineScope) {
        let session_id = session.id().clone();
        let (admitted, permits) = match admission {
            Some(admission) => {
                let (scope, permits) = admission.into_scope_and_permits();
                (Some(scope), permits)
            }
            None => (None, Vec::new()),
        };
        (
            Self {
                session: Some(session),
                epoch: Some(epoch),
                slot: Some(slot),
                permits,
                armed: false,
            },
            QuarantineScope {
                session_id,
                admitted,
            },
        )
    }

    /// Arm drop-time cleanup before starting a server transaction.
    pub(crate) fn arm(&mut self) {
        debug_assert!(self.slot.is_some(), "cannot arm without a cleanup slot");
        self.armed = true;
    }

    /// Disarm cleanup and release the reserved slot after clean settlement.
    pub(crate) fn disarm(&mut self) {
        self.armed = false;
        self.slot = None;
    }

    pub(crate) fn as_mut(&mut self) -> &mut ClientSession {
        self.session
            .as_mut()
            .expect("quarantined session still owned by caller")
    }

    pub(crate) fn operation_time(&self) -> Option<Timestamp> {
        self.session
            .as_ref()
            .and_then(ClientSession::operation_time)
    }

    /// Release caller permits immediately and quarantine `ClientSession` in one
    /// background `killSessions` task under its pre-reserved [`CleanupSlot`].
    pub(crate) fn quarantine(&mut self) {
        self.armed = false;
        let permit_id = self.permits.first().and_then(MemberPermit::diagnostic_id);
        self.permits.clear();
        self.spawn_kill(Vec::new(), permit_id);
    }

    fn spawn_kill(&mut self, permits: Vec<MemberPermit>, permit_id: Option<u64>) {
        let (Some(session), Some(epoch), Some(CleanupSlot { permit, capacity })) =
            (self.session.take(), self.epoch.take(), self.slot.take())
        else {
            return;
        };
        let lsid = session.id().clone();
        let retained = RetainedSession::new(session, Arc::clone(&capacity.metrics));
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            tracing::warn!(
                capacity = capacity.capacity,
                epoch = epoch.epoch(),
                retained = capacity.retained_sessions(),
                "quarantined transaction has no runtime to end its session; retiring isolated client"
            );
            finish_ambiguous_kill(&capacity, epoch, retained, permit, permits, None, None);
            return;
        };
        let task_guard = CleanupTaskGuard::new(Arc::clone(&capacity.metrics));
        let cleanup = runtime.spawn(
            async move {
                let mut timing = CommandTiming::start("kill_session", Some(&lsid));
                if let Some(timing) = &mut timing {
                    timing.set_permit(permit_id);
                }
                let result = tokio::time::timeout(
                    capacity.kill_deadline,
                    capacity.run_kill(epoch.client(), &lsid),
                )
                .await;
                if let Some(timing) = &mut timing {
                    match &result {
                        Ok(result) => timing.finish(result, None),
                        Err(_) => timing.deadline(),
                    }
                }
                match result {
                    Ok(Ok(())) => {
                        tracing::debug!(
                            epoch = epoch.epoch(),
                            "ended the session of a quarantined transaction"
                        );
                        drop(retained);
                        drop(epoch);
                        drop(permits);
                        drop(task_guard);
                        drop(permit);
                    }
                    Ok(Err(error)) => {
                        finish_ambiguous_kill(
                            &capacity,
                            epoch,
                            retained,
                            permit,
                            permits,
                            Some(task_guard),
                            Some(&error),
                        );
                    }
                    Err(_) => {
                        finish_ambiguous_kill(
                            &capacity,
                            epoch,
                            retained,
                            permit,
                            permits,
                            Some(task_guard),
                            None,
                        );
                    }
                }
            }
            .in_current_span(),
        );
        track_cleanup(cleanup);
    }
}

fn finish_ambiguous_kill(
    capacity: &QuarantineCapacity,
    epoch: Arc<IsolatedClientEpoch>,
    mut retained: RetainedSession,
    permit: OwnedSemaphorePermit,
    permits: Vec<MemberPermit>,
    task_guard: Option<CleanupTaskGuard>,
    error: Option<&mongodb::error::Error>,
) {
    let retired_epoch = epoch.epoch();
    // Stash the ClientSession on the retiring epoch BEFORE detaching it so its
    // lsid can neither re-enter an active pool nor trigger drop-time aborts
    // prior to the retired client's immediate shutdown.
    if let Some(session) = retained.take_session() {
        epoch.stash_retired_session(session);
    }
    let rotated = capacity.pool.retire_epoch(&epoch);
    drop(retained);
    drop(epoch);
    drop(permits);
    drop(task_guard);
    drop(permit);
    tracing::warn!(
        error = error.map(tracing::field::display),
        timed_out = error.is_none(),
        retired_epoch,
        rotated,
        epoch_rotations = capacity.pool.rotations(),
        capacity = capacity.capacity,
        retained = capacity.retained_sessions(),
        cleanup_tasks = capacity.active_cleanup_tasks(),
        "quarantined transaction killSessions ambiguous; retired isolated client and reclaimed capacity"
    );
}

impl Drop for QuarantinedSession {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let permits = std::mem::take(&mut self.permits);
        let permit_id = permits.first().and_then(MemberPermit::diagnostic_id);
        self.spawn_kill(permits, permit_id);
    }
}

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

use super::command_timing::CommandTiming;
use super::guarded::{
    first_permit_id, kill_session, track_cleanup, AdmittedScope, AdmittedTransaction, HeldPermit,
    ADMITTED_SESSION, KILL_DEADLINE,
};
use super::isolated_pool::{IsolatedClientEpoch, IsolatedClientPool};
use super::quarantine_metrics::{CleanupTaskGuard, QuarantineMetrics, RetainedSession};
use super::terminal_rules::{
    ambiguous_session, kill_custody, quarantine_admission, quarantine_capacity, quarantine_cleanup,
    quarantine_drop, quarantine_runtime, quarantine_session_pair, scoped_quarantine,
    AmbiguousSession, KillCustody, KillReply, QuarantineDrop, QuarantineRuntime,
};

/// Default upper bound on concurrently active quarantined sessions and
/// in-flight background `killSessions` cleanup tasks per store.
pub use super::terminal_rules::DEFAULT_QUARANTINE_CAPACITY;

/// Returned immediately when all active transaction cleanup slots are genuinely busy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QuarantineCapacityExhausted;

tokio::task_local! {
    static QUARANTINED_SESSION: Document;
}

// formal: core — Compare the session with the quarantine scope of this task. | Tokio task local and BSON equality | The scope supplies its session. Also decided by transaction_terminal::terminal_rules::quarantine_session_pair. | transaction_terminal::terminal_rules::scoped_quarantine
pub(super) fn session_is_quarantined(session: &Document) -> bool {
    scoped_quarantine(
        QUARANTINED_SESSION.try_with(|id| quarantine_session_pair(id, session, Document::eq)),
    )
}

/// Bounded cleanup-capacity and isolated-client authority shared across a
/// store's deadline-bounded transactions.
///
/// Reserves one [`CleanupSlot`] immediately before starting each transaction
/// (failing immediately with [`QuarantineCapacityExhausted`] when all slots
/// are genuinely busy) and runs transactions on an isolated `mongodb::Client`
/// epoch rotated on any ambiguous `killSessions` outcome, reclaiming capacity
/// immediately once the affected `lsid` is isolated behind the retired client.
pub struct QuarantineCapacity {
    capacity: usize,
    kill_deadline: Duration,
    slots: Arc<Semaphore>,
    pool: IsolatedClientPool,
    metrics: Arc<QuarantineMetrics>,
}

impl QuarantineCapacity {
    // formal: no decision — Use the fixed capacity and deadline with isolated clients.
    pub fn with_options(options: ClientOptions) -> Self {
        Self::new_with_pool(
            DEFAULT_QUARANTINE_CAPACITY,
            KILL_DEADLINE,
            IsolatedClientPool::from_options(options),
            QuarantineMetrics::default(),
        )
    }

    // formal: no decision — Use the fixed capacity and deadline with the shared client.
    pub fn with_fallback_client(client: Client) -> Self {
        Self::new_with_pool(
            DEFAULT_QUARANTINE_CAPACITY,
            KILL_DEADLINE,
            IsolatedClientPool::fallback(client),
            QuarantineMetrics::default(),
        )
    }

    // formal: core — Require 1 to 64 slots and a positive deadline of at most ten seconds. Keep both limits exactly. | tokio::sync::Semaphore | The semaphore supplies the capacity slots. | transaction_terminal::terminal_rules::quarantine_capacity
    fn new_with_pool(
        capacity: usize,
        kill_deadline: Duration,
        pool: IsolatedClientPool,
        metrics: QuarantineMetrics,
    ) -> Self {
        let Some((capacity, deadline_nanos)) =
            quarantine_capacity(capacity, kill_deadline.as_nanos())
        else {
            if capacity == 0 {
                panic!("quarantine capacity must be non-zero");
            }
            panic!("quarantine requires at most 64 slots and a deadline in (0, 10s]");
        };
        Self {
            capacity,
            kill_deadline: Duration::from_nanos(deadline_nanos),
            slots: Arc::new(Semaphore::new(capacity)),
            pool,
            metrics: Arc::new(metrics),
        }
    }

    /// Use isolated clients with explicit limits and track peaks and retirements.
    ///
    /// # Panics
    /// Panics unless the capacity is 1 to 64 and the deadline is positive
    /// and at most ten seconds.
    // formal: no decision — Pass both limits to the common constructor and enable counters.
    pub fn with_limits(capacity: usize, kill_deadline: Duration, options: ClientOptions) -> Self {
        let pool = IsolatedClientPool::from_options(options);
        pool.track_retired_clients();
        Self::new_with_pool(
            capacity,
            kill_deadline,
            pool,
            QuarantineMetrics::tracking_peaks(),
        )
    }

    /// Immediately reserve an active cleanup slot without waiting. Fails with
    /// [`QuarantineCapacityExhausted`] when all slots are genuinely busy.
    // formal: blocked — Take one free slot or refuse at once. | tokio::sync::Semaphore | The semaphore alone refuses a slot. | transaction_terminal::busy_cleanup_slots_refuse_without_waiting
    pub fn try_reserve(self: &Arc<Self>) -> Result<CleanupSlot, QuarantineCapacityExhausted> {
        let permit = Arc::clone(&self.slots)
            .try_acquire_owned()
            .map_err(|_| QuarantineCapacityExhausted)?;
        Ok(CleanupSlot {
            permit,
            capacity: Arc::clone(self),
        })
    }

    /// Check out the current active isolated driver client epoch.
    // formal: no decision — Forward to the isolated client pool.
    pub fn checkout_client(&self) -> mongodb::error::Result<Arc<IsolatedClientEpoch>> {
        self.pool.checkout()
    }

    // formal: core — Report saturation exactly when the semaphore's available count is zero. | tokio::sync::Semaphore | The semaphore supplies the actual count. | transaction_terminal::terminal_rules::quarantine_capacity
    pub fn is_saturated(&self) -> bool {
        quarantine_capacity(
            self.slots.available_permits(),
            self.kill_deadline.as_nanos(),
        )
        .is_none()
    }

    // formal: no decision — Read the current counter.
    pub fn retained_sessions(&self) -> usize {
        self.metrics.active_retained_sessions.load(Ordering::SeqCst)
    }

    // formal: no decision — Read the current counter.
    pub fn active_cleanup_tasks(&self) -> usize {
        self.metrics.active_cleanup_tasks.load(Ordering::SeqCst)
    }

    #[doc(hidden)]
    // formal: no decision — Read the test counter.
    pub fn peak_retained_sessions(&self) -> usize {
        self.metrics
            .peak_retained_sessions()
            .expect("quarantine peak tracking must be enabled in tests")
    }

    #[doc(hidden)]
    // formal: no decision — Read the test counter.
    pub fn peak_cleanup_tasks(&self) -> usize {
        self.metrics
            .peak_cleanup_tasks()
            .expect("quarantine peak tracking must be enabled in tests")
    }

    #[doc(hidden)]
    // formal: no decision — Read the free slots.
    pub fn available_slots(&self) -> usize {
        self.slots.available_permits()
    }

    #[doc(hidden)]
    // formal: no decision — Read the current client epoch.
    pub fn current_epoch(&self) -> Option<u64> {
        self.pool.current_epoch()
    }

    #[doc(hidden)]
    // formal: no decision — Read the rotation counter.
    pub fn epoch_rotations(&self) -> usize {
        self.pool.rotations()
    }

    #[doc(hidden)]
    // formal: no decision — Read the test counter.
    pub fn retired_clients(&self) -> usize {
        self.pool
            .retired_clients()
            .expect("retired client tracking must be enabled in tests")
    }

    #[doc(hidden)]
    // formal: no decision — Read the pool's mode.
    pub fn uses_isolated_clients(&self) -> bool {
        self.pool.uses_isolated_clients()
    }
}

/// Pre-reserved active cleanup slot held through transaction completion or
/// until a single `killSessions` attempt settles (and isolates any ambiguous
/// `lsid` behind a retired client epoch).
pub struct CleanupSlot {
    permit: OwnedSemaphorePermit,
    capacity: Arc<QuarantineCapacity>,
}

/// Task-local scope marking a session's cleanup as owned by its paired
/// [`QuarantinedSession`], suppressing duplicate per-command `KillOnDrop`
/// guards in `commit_guarded`, `abort_guarded`, and `abort_with_acknowledgment`.
pub struct QuarantineScope {
    session_id: Document,
    admitted: Option<AdmittedScope>,
}

impl QuarantineScope {
    #[inline(never)]
    // formal: no decision — Run the attempt in the quarantine and admission scopes.
    pub fn run<T>(self, attempt: impl Future<Output = T>) -> impl Future<Output = T> {
        run_quarantined_boxed(self, Box::pin(attempt))
    }
}

// formal: blocked — Enter the admission scope only when there is one. | tokio task local | Both paths name the quarantined session. | transaction_terminal::a_cancelled_terminal_guard_replaces_only_the_uncovered_session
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
pub struct QuarantinedSession {
    // Field drop order is load-bearing: drop ClientSession before dropping the
    // epoch handle so a retired epoch only initiates shutdown once its active
    // sessions have exited.
    session: Option<ClientSession>,
    epoch: Option<Arc<IsolatedClientEpoch>>,
    slot: Option<CleanupSlot>,
    permits: Vec<HeldPermit>,
    armed: bool,
}

impl QuarantinedSession {
    // formal: no decision — Own the session without an admission.
    pub fn new(
        session: ClientSession,
        epoch: Arc<IsolatedClientEpoch>,
        slot: CleanupSlot,
    ) -> (Self, QuarantineScope) {
        Self::with_admission(session, epoch, slot, None)
    }

    // formal: core — Move the admissions into the single cleanup owner. | MongoDB driver and owned cleanup slot | The owner takes the exact admission and its ordered permits. | transaction_terminal::terminal_rules::quarantine_admission
    pub fn with_admission(
        session: ClientSession,
        epoch: Arc<IsolatedClientEpoch>,
        slot: CleanupSlot,
        admission: Option<AdmittedTransaction>,
    ) -> (Self, QuarantineScope) {
        let session_id = session.id().clone();
        let (admitted, permits) =
            quarantine_admission(admission.map(AdmittedTransaction::into_scope_and_permits));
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
    // formal: no decision — Turn on drop-time cleanup.
    pub fn arm(&mut self) {
        debug_assert!(self.slot.is_some(), "cannot arm without a cleanup slot");
        self.armed = true;
    }

    /// Disarm cleanup and release the reserved slot after clean settlement.
    // formal: no decision — Turn off cleanup and free the slot.
    pub fn disarm(&mut self) {
        self.armed = false;
        self.slot = None;
    }

    // formal: no decision — Borrow the owned session.
    pub fn as_mut(&mut self) -> &mut ClientSession {
        self.session
            .as_mut()
            .expect("quarantined session still owned by caller")
    }

    // formal: no decision — Read the driver's operation time.
    pub fn operation_time(&self) -> Option<Timestamp> {
        self.session
            .as_ref()
            .and_then(ClientSession::operation_time)
    }

    /// Release caller permits immediately and quarantine `ClientSession` in one
    /// background `killSessions` task under its pre-reserved [`CleanupSlot`].
    // formal: no decision — Free the admissions first, then start the one cleanup.
    pub fn quarantine(&mut self) {
        self.armed = false;
        let permit_id = first_permit_id(&self.permits);
        self.permits.clear();
        self.spawn_kill(Vec::new(), permit_id);
    }

    // formal: open — Start one cleanup with the original custody and retire on a failed runtime lookup or unconfirmed kill. | Tokio and MongoDB driver | quarantine_runtime carries the failed lookup explicitly and kill_custody judges a sent command's reply. | quarantine_runtime_rule
    fn spawn_kill(&mut self, permits: Vec<HeldPermit>, permit_id: Option<u64>) {
        let observed = quarantine_cleanup(self.session.take(), self.epoch.take(), self.slot.take())
            .map(|(session, epoch, slot)| {
                let lsid = session.id().clone();
                let retained = RetainedSession::new(session, Arc::clone(&slot.capacity.metrics));
                (
                    (epoch, slot, lsid, retained),
                    tokio::runtime::Handle::try_current(),
                )
            });
        let ((epoch, CleanupSlot { permit, capacity }, lsid, retained), runtime) =
            match quarantine_runtime(observed) {
                QuarantineRuntime::NoCustody => return,
                QuarantineRuntime::Kill(held, runtime) => (held, runtime),
                QuarantineRuntime::RetireWithoutKill(
                    (epoch, CleanupSlot { permit, capacity }, _, retained),
                    error,
                ) => {
                    tracing::warn!(
                        %error,
                        capacity = capacity.capacity,
                        epoch = epoch.epoch(),
                        retained = capacity.retained_sessions(),
                        "quarantined transaction has no runtime to end its session; retiring isolated client"
                    );
                    finish_ambiguous_kill(
                        &capacity,
                        epoch,
                        retained,
                        permit,
                        permits,
                        AmbiguousKill::NoRuntime,
                    );
                    return;
                }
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
                    kill_session(epoch.client(), &lsid),
                )
                .await;
                if let Some(timing) = &mut timing {
                    match &result {
                        Ok(result) => timing.finish(result, None),
                        Err(_) => timing.deadline(),
                    }
                }
                let (reply, error) = match result {
                    Ok(Ok(())) => (KillReply::Acknowledged, None),
                    Ok(Err(error)) => (KillReply::Refused, Some(error)),
                    Err(_) => (KillReply::DeadlineElapsed, None),
                };
                match kill_custody(&reply) {
                    KillCustody::ReturnSession => {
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
                    KillCustody::RetireEpoch => finish_ambiguous_kill(
                        &capacity,
                        epoch,
                        retained,
                        permit,
                        permits,
                        AmbiguousKill::Sent {
                            task_guard,
                            error: error.as_ref(),
                        },
                    ),
                }
            }
            .in_current_span(),
        );
        track_cleanup(cleanup);
    }
}

enum AmbiguousKill<'a> {
    NoRuntime,
    Sent {
        task_guard: CleanupTaskGuard,
        error: Option<&'a mongodb::error::Error>,
    },
}

// formal: core — Keep the original session out of the active pool and retire its client epoch before releasing capacity and admissions. | MongoDB driver and Tokio owned semaphore permit | The body stashes the session that the rule returns, then retires the epoch. | transaction_terminal::terminal_rules::ambiguous_session
fn finish_ambiguous_kill(
    capacity: &QuarantineCapacity,
    epoch: Arc<IsolatedClientEpoch>,
    mut retained: RetainedSession,
    permit: OwnedSemaphorePermit,
    permits: Vec<HeldPermit>,
    attempt: AmbiguousKill<'_>,
) {
    let retired_epoch = epoch.epoch();
    // Stash the ClientSession on the retiring epoch BEFORE detaching it so its
    // lsid can neither re-enter an active pool nor trigger drop-time aborts
    // prior to the retired client's immediate shutdown.
    if let AmbiguousSession::StashBeforeRetiring(session) =
        ambiguous_session(retained.take_session())
    {
        epoch.stash_retired_session(session);
    }
    let runtime_unavailable = matches!(&attempt, AmbiguousKill::NoRuntime);
    let (rotated, task_guard, error) = match attempt {
        AmbiguousKill::NoRuntime => (
            capacity.pool.retire_epoch_without_prebuild(&epoch),
            None,
            None,
        ),
        AmbiguousKill::Sent { task_guard, error } => {
            (capacity.pool.retire_epoch(&epoch), Some(task_guard), error)
        }
    };
    drop(retained);
    drop(epoch);
    drop(permits);
    drop(task_guard);
    drop(permit);
    tracing::warn!(
        error = error.map(tracing::field::display),
        runtime_unavailable,
        timed_out = !runtime_unavailable && error.is_none(),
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
    // formal: core — Start one quarantine cleanup on an armed drop and transfer every held permit. | Rust Drop, Tokio task and MongoDB driver | The destructor hands over the permits only when the rule says so. | transaction_terminal::terminal_rules::quarantine_drop
    fn drop(&mut self) {
        if let QuarantineDrop::CarryPermits = quarantine_drop(self.armed) {
            let permits = std::mem::take(&mut self.permits);
            let permit_id = first_permit_id(&permits);
            self.spawn_kill(permits, permit_id);
        }
    }
}

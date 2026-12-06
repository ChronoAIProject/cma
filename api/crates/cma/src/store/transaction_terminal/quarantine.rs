//! Bounded session quarantine and lsid retirement for deadline-bounded MongoDB transactions.
use std::collections::VecDeque;
use std::future::Future;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mongodb::bson::{Document, Timestamp};
use mongodb::{Client, ClientSession};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::time::Instant;
use tracing::Instrument as _;

use crate::store::agent_ownership::admission::MemberPermit;
use crate::store::member_write_diagnostics::CommandTiming;

use super::{kill_session, track_cleanup, AdmittedTransaction, ADMITTED_SESSION, KILL_DEADLINE};

/// Default upper bound on concurrently retained quarantined/retired sessions
/// and background `killSessions` cleanup tasks per store.
pub(crate) const DEFAULT_QUARANTINE_CAPACITY: usize = 64;

/// Matches MongoDB's default 30-minute `logicalSessionTimeoutMinutes` so an
/// ambiguously-killed session is only dropped once `ServerSessionPool` treats
/// it as expired and discards it instead of returning its `lsid` to the pool.
pub(crate) const DEFAULT_RETIRE_TTL: Duration = Duration::from_secs(30 * 60);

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

#[derive(Default)]
struct QuarantineMetrics {
    active_retained_sessions: AtomicUsize,
    active_cleanup_tasks: AtomicUsize,
    #[cfg(test)]
    peak_retained_sessions: AtomicUsize,
    #[cfg(test)]
    peak_cleanup_tasks: AtomicUsize,
}

impl QuarantineMetrics {
    fn record_add(active: &AtomicUsize, #[cfg(test)] peak: &AtomicUsize) {
        let current = active.fetch_add(1, Ordering::SeqCst) + 1;
        #[cfg(test)]
        peak.fetch_max(current, Ordering::SeqCst);
        #[cfg(not(test))]
        let _ = current;
    }
}

/// Bounded cleanup-capacity authority shared across a store's deadline-bounded
/// transactions. Reserves one [`CleanupSlot`] before starting each transaction
/// and holds it through safe release or retired-session expiry.
pub(crate) struct QuarantineCapacity {
    capacity: usize,
    kill_deadline: Duration,
    retire_ttl: Duration,
    slots: Arc<Semaphore>,
    retired: Mutex<VecDeque<RetiredSession>>,
    metrics: Arc<QuarantineMetrics>,
    #[cfg(test)]
    kill_hook: Option<KillHook>,
}

impl Default for QuarantineCapacity {
    fn default() -> Self {
        Self::new(
            DEFAULT_QUARANTINE_CAPACITY,
            KILL_DEADLINE,
            DEFAULT_RETIRE_TTL,
        )
    }
}

impl QuarantineCapacity {
    pub(crate) fn new(capacity: usize, kill_deadline: Duration, retire_ttl: Duration) -> Self {
        assert!(capacity > 0, "quarantine capacity must be non-zero");
        Self {
            capacity,
            kill_deadline,
            retire_ttl,
            slots: Arc::new(Semaphore::new(capacity)),
            retired: Mutex::new(VecDeque::new()),
            metrics: Arc::new(QuarantineMetrics::default()),
            #[cfg(test)]
            kill_hook: None,
        }
    }

    #[cfg(test)]
    pub(crate) fn for_test(capacity: usize, kill_deadline: Duration) -> Self {
        Self::new(capacity, kill_deadline, DEFAULT_RETIRE_TTL)
    }

    #[cfg(test)]
    pub(crate) fn with_retire_ttl_for_test(mut self, retire_ttl: Duration) -> Self {
        self.retire_ttl = retire_ttl;
        self
    }

    #[cfg(test)]
    pub(crate) fn with_kill_hook_for_test(mut self, hook: KillHook) -> Self {
        self.kill_hook = Some(hook);
        self
    }

    /// Reserve a bounded cleanup slot before starting a transaction, strictly
    /// within the caller's original deadline.
    pub(crate) async fn reserve(self: &Arc<Self>, deadline: Instant) -> Option<CleanupSlot> {
        if Instant::now() >= deadline {
            return None;
        }
        loop {
            self.reap_expired();
            let wait_until = match self.next_retire_expiry() {
                Some(expiry) if expiry < deadline => expiry,
                _ => deadline,
            };
            match tokio::time::timeout_at(wait_until, Arc::clone(&self.slots).acquire_owned()).await
            {
                Ok(Ok(permit)) => {
                    return Some(CleanupSlot {
                        permit,
                        capacity: Arc::clone(self),
                    });
                }
                Ok(Err(_)) => return None,
                Err(_) if Instant::now() >= deadline => return None,
                Err(_) => {}
            }
        }
    }

    pub(crate) fn reap_expired(&self) {
        let now = Instant::now();
        let mut expired = Vec::new();
        {
            let mut retired = self.retired.lock().expect("quarantine retired lock");
            while retired
                .front()
                .is_some_and(|entry| entry.retire_until <= now)
            {
                expired.push(retired.pop_front().expect("checked front"));
            }
        }
        // Drop expired sessions and release their permits outside the mutex.
        drop(expired);
    }

    fn next_retire_expiry(&self) -> Option<Instant> {
        self.retired
            .lock()
            .expect("quarantine retired lock")
            .front()
            .map(|entry| entry.retire_until)
    }

    fn retire(&self, session: RetainedSession, permit: OwnedSemaphorePermit) {
        self.reap_expired();
        let retire_until = Instant::now() + self.retire_ttl;
        self.retired
            .lock()
            .expect("quarantine retired lock")
            .push_back(RetiredSession {
                _session: session,
                _permit: permit,
                retire_until,
            });
    }

    pub(crate) fn retained_sessions(&self) -> usize {
        self.metrics.active_retained_sessions.load(Ordering::SeqCst)
    }

    pub(crate) fn active_cleanup_tasks(&self) -> usize {
        self.metrics.active_cleanup_tasks.load(Ordering::SeqCst)
    }

    #[cfg(test)]
    pub(crate) fn peak_retained_sessions(&self) -> usize {
        self.metrics.peak_retained_sessions.load(Ordering::SeqCst)
    }

    #[cfg(test)]
    pub(crate) fn peak_cleanup_tasks(&self) -> usize {
        self.metrics.peak_cleanup_tasks.load(Ordering::SeqCst)
    }

    #[cfg(test)]
    pub(crate) fn retired_sessions(&self) -> usize {
        self.retired.lock().expect("quarantine retired lock").len()
    }

    #[cfg(test)]
    pub(crate) fn available_slots(&self) -> usize {
        self.slots.available_permits()
    }

    async fn run_kill(&self, client: &Client, lsid: &Document) -> mongodb::error::Result<()> {
        #[cfg(test)]
        if let Some(hook) = &self.kill_hook {
            return hook(client.clone(), lsid.clone()).await;
        }
        kill_session(client, lsid).await
    }
}

/// Pre-reserved cleanup capacity slot held through transaction completion,
/// definitive `killSessions` release, or retired-session expiry.
pub(crate) struct CleanupSlot {
    permit: OwnedSemaphorePermit,
    capacity: Arc<QuarantineCapacity>,
}

struct RetainedSession {
    session: Option<ClientSession>,
    metrics: Arc<QuarantineMetrics>,
}

impl RetainedSession {
    fn new(session: ClientSession, metrics: Arc<QuarantineMetrics>) -> Self {
        QuarantineMetrics::record_add(
            &metrics.active_retained_sessions,
            #[cfg(test)]
            &metrics.peak_retained_sessions,
        );
        Self {
            session: Some(session),
            metrics,
        }
    }
}

impl Drop for RetainedSession {
    fn drop(&mut self) {
        drop(self.session.take());
        self.metrics
            .active_retained_sessions
            .fetch_sub(1, Ordering::SeqCst);
    }
}

struct CleanupTaskGuard(Arc<QuarantineMetrics>);

impl CleanupTaskGuard {
    fn new(metrics: Arc<QuarantineMetrics>) -> Self {
        QuarantineMetrics::record_add(
            &metrics.active_cleanup_tasks,
            #[cfg(test)]
            &metrics.peak_cleanup_tasks,
        );
        Self(metrics)
    }
}

impl Drop for CleanupTaskGuard {
    fn drop(&mut self) {
        self.0.active_cleanup_tasks.fetch_sub(1, Ordering::SeqCst);
    }
}

struct RetiredSession {
    // Field order is load-bearing: drop the ClientSession and decrement the
    // retained counter before releasing the semaphore permit. Holds no strong
    // reference back to QuarantineCapacity so store drop frees retired entries.
    _session: RetainedSession,
    _permit: OwnedSemaphorePermit,
    retire_until: Instant,
}

/// Task-local scope marking a session's cleanup as owned by its paired
/// [`QuarantinedSession`], suppressing duplicate per-command `KillOnDrop`
/// guards in `commit_guarded`, `abort_guarded`, and `abort_with_acknowledgment`.
pub(crate) struct QuarantineScope {
    session_id: Document,
    admitted: Option<(Document, Option<u64>)>,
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
/// Owns the `ClientSession`, its pre-reserved [`CleanupSlot`], and any
/// admitted `MemberPermit`s so at most one `killSessions` command is ever
/// scheduled. Returns the session to the pool only on definitive safe
/// acknowledgment; retires its `lsid` while keeping the slot on ambiguous
/// or timed-out cleanup.
pub(crate) struct QuarantinedSession {
    session: Option<ClientSession>,
    slot: Option<CleanupSlot>,
    permits: Vec<MemberPermit>,
    armed: bool,
}

impl QuarantinedSession {
    pub(crate) fn new(session: ClientSession, slot: CleanupSlot) -> (Self, QuarantineScope) {
        Self::with_admission(session, slot, None)
    }

    pub(crate) fn with_admission(
        session: ClientSession,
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
        let (Some(session), Some(CleanupSlot { permit, capacity })) =
            (self.session.take(), self.slot.take())
        else {
            return;
        };
        let client = session.client();
        let lsid = session.id().clone();
        let retained = RetainedSession::new(session, Arc::clone(&capacity.metrics));
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            tracing::warn!(
                capacity = capacity.capacity,
                retained = capacity.retained_sessions(),
                "quarantined transaction has no runtime to end its session; retiring lsid"
            );
            capacity.retire(retained, permit);
            drop(permits);
            return;
        };
        let task_guard = CleanupTaskGuard::new(Arc::clone(&capacity.metrics));
        let cleanup = runtime.spawn(
            async move {
                let mut timing = CommandTiming::start("kill_session", Some(&lsid));
                if let Some(timing) = &mut timing {
                    timing.set_permit(permit_id);
                }
                let result =
                    tokio::time::timeout(capacity.kill_deadline, capacity.run_kill(&client, &lsid))
                        .await;
                if let Some(timing) = &mut timing {
                    match &result {
                        Ok(result) => timing.finish(result, None),
                        Err(_) => timing.deadline(),
                    }
                }
                match result {
                    Ok(Ok(())) => {
                        tracing::debug!("ended the session of a quarantined transaction");
                        drop(retained);
                        drop(permits);
                        drop(task_guard);
                        drop(permit);
                    }
                    Ok(Err(error)) => {
                        finish_ambiguous_kill(
                            &capacity,
                            retained,
                            permit,
                            permits,
                            task_guard,
                            Some(&error),
                        );
                    }
                    Err(_) => {
                        finish_ambiguous_kill(
                            &capacity, retained, permit, permits, task_guard, None,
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
    retained: RetainedSession,
    permit: OwnedSemaphorePermit,
    permits: Vec<MemberPermit>,
    task_guard: CleanupTaskGuard,
    error: Option<&mongodb::error::Error>,
) {
    tracing::warn!(
        error = error.map(tracing::field::display),
        timed_out = error.is_none(),
        capacity = capacity.capacity,
        retained = capacity.retained_sessions(),
        cleanup_tasks = capacity.active_cleanup_tasks(),
        "quarantined transaction killSessions ambiguous; retiring lsid from reuse"
    );
    capacity.retire(retained, permit);
    drop(permits);
    drop(task_guard);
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

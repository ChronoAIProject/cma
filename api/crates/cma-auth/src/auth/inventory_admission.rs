//! Bound and spread distinct bearer verifications from concurrent reads.
use std::{
    sync::{Mutex, OnceLock, Weak},
    time::Duration,
};
use tokio::{
    sync::{watch, Notify},
    time::Instant,
};

use super::{
    identity_retry::{capacity_failure, MAX_VERIFICATIONS},
    verification_error::VerificationFailure,
};

const SMALL_BATCH: u32 = 8;
pub(super) const MAX_INVENTORY: usize = 2 * MAX_VERIFICATIONS;
const GATHER: Duration = Duration::from_millis(150);
const PROFILE_GATHER: Duration = Duration::from_millis(20);
// A read can queue behind a profile request, which needs two provider calls.
pub(super) const MAX_DELAY: Duration = Duration::from_millis(5_450);

/// A request can join a verification already in progress. Credit just its
/// overlap with issuer admission, never provider I/O or handler time.
pub struct SubmissionDeadline {
    original: Instant,
    wait: OnceLock<(Instant, watch::Receiver<Option<Instant>>)>,
    dispatched: OnceLock<Option<Instant>>,
}

tokio::task_local! { static SUBMISSION: Weak<SubmissionDeadline>; }

impl SubmissionDeadline {
    pub fn new(original: Instant) -> Self {
        Self {
            original,
            wait: OnceLock::new(),
            dispatched: OnceLock::new(),
        }
    }

    pub async fn scope<F: std::future::Future>(weak: Weak<Self>, request: F) -> F::Output {
        SUBMISSION.scope(weak, request).await
    }

    pub(super) fn joining(admitted: &watch::Sender<Option<Instant>>) {
        let _ = SUBMISSION.try_with(|weak| {
            if let Some(request) = weak.upgrade() {
                let now = Instant::now();
                if now < request.original {
                    let _ = request.wait.set((now, admitted.subscribe()));
                }
            }
        });
    }

    pub fn until(&self) -> Instant {
        let Some((joined, admitted)) = self.wait.get() else {
            return self.original;
        };
        let end = admitted.borrow().unwrap_or_else(Instant::now);
        self.original + end.saturating_duration_since(*joined).min(MAX_DELAY)
    }

    // Race dispatch against closing admission exactly once. Extending the
    // wait for a running handler must never let a late handler start.
    pub fn start_if_live(&self) -> bool {
        self.dispatched
            .get_or_init(|| {
                let now = Instant::now();
                (now < self.until()).then_some(now)
            })
            .is_some()
    }

    pub async fn expired(&self) -> Option<Instant> {
        tokio::time::sleep_until(self.original).await;
        if let Some((_, admitted)) = self.wait.get() {
            let mut admitted = admitted.clone();
            let _ = tokio::time::timeout_at(
                self.original + MAX_DELAY,
                admitted.wait_for(Option::is_some),
            )
            .await;
            tokio::time::sleep_until(self.until()).await;
        }
        *self.dispatched.get_or_init(|| None)
    }
}

#[derive(Default)]
struct Demand {
    active: usize,
    calls: u32,
    peak: u32,
    next: Option<Instant>,
    interactive_until: Option<Instant>,
}

#[cfg(test)]
mod deadline_tests {
    use super::*;
    use std::sync::Arc;

    fn join(
        original: Instant,
        admitted: &watch::Sender<Option<Instant>>,
    ) -> Arc<SubmissionDeadline> {
        let request = Arc::new(SubmissionDeadline::new(original));
        SUBMISSION.sync_scope(Arc::downgrade(&request), || {
            SubmissionDeadline::joining(admitted)
        });
        request
    }

    #[tokio::test(start_paused = true)]
    async fn closing_admission_preserves_exactly_one_start_and_never_opens_a_late_write() {
        let now = Instant::now();
        let until = now + Duration::from_secs(4);
        let admitted = SubmissionDeadline::new(until);
        let late = SubmissionDeadline::new(until);
        assert!(admitted.start_if_live());
        tokio::time::advance(Duration::from_secs(4)).await;
        assert!(!late.start_if_live());
        assert_eq!(late.expired().await, None);
        assert_eq!(admitted.expired().await, Some(now));
        assert!(!late.start_if_live());
    }

    #[tokio::test(start_paused = true)]
    async fn each_submission_credits_only_its_own_queue_wait() {
        let started = Instant::now();
        let original = started + Duration::from_secs(4);
        let admitted = watch::Sender::default();
        let first = join(original, &admitted);
        tokio::time::advance(Duration::from_secs(2)).await;
        let second = join(original + Duration::from_secs(2), &admitted);
        let expiry = tokio::spawn(async move { first.expired().await });
        tokio::time::advance(Duration::from_secs(3)).await;
        assert!(!expiry.is_finished());
        admitted.send_replace(Some(Instant::now()));
        let after_admission = join(original + Duration::from_secs(6), &admitted);
        assert_eq!(expiry.await.unwrap(), None);
        assert_eq!(Instant::now() - started, Duration::from_secs(9));
        assert_eq!(second.until(), Instant::now());
        assert_eq!(after_admission.until(), original + Duration::from_secs(6));
    }

    #[tokio::test(start_paused = true)]
    async fn a_queue_cannot_reopen_an_expired_request_or_exceed_its_cap() {
        let original = Instant::now() + Duration::from_secs(4);
        let admitted = watch::Sender::default();
        let waiting = join(original, &admitted);
        tokio::time::sleep_until(original).await;
        let late = join(original, &admitted);
        assert_eq!(waiting.expired().await, None);
        assert_eq!(waiting.until(), original + MAX_DELAY);
        assert_eq!(late.until(), original);
        assert_eq!(Instant::now(), original + MAX_DELAY);
    }
}

impl Demand {
    fn interactive(&self) -> bool {
        self.interactive_until.is_some_and(|at| at > Instant::now())
    }
}

#[derive(Default)]
pub(super) struct InventoryAdmission {
    demand: Mutex<Demand>,
    uncongested: Notify,
}

pub(super) struct InventoryPermit<'a> {
    gate: &'a InventoryAdmission,
    calls: u32,
}

impl Drop for InventoryPermit<'_> {
    fn drop(&mut self) {
        let mut demand = self.gate.demand.lock().expect("inventory demand");
        demand.active -= 1;
        demand.calls -= self.calls;
        if demand.calls <= SMALL_BATCH {
            drop(demand);
            self.gate.uncongested.notify_waiters();
        }
    }
}

impl InventoryAdmission {
    // Immediate work never waits for inventory. Only its start affects the
    // next burst of reads. No credential or verification result is retained.
    pub(super) fn observe_interactive(&self) {
        let mut demand = self.demand.lock().expect("inventory demand");
        demand.interactive_until = Some(Instant::now() + Duration::from_secs(1));
    }

    pub(super) async fn admit(
        &self,
        expedited: &Notify,
        profile: bool,
    ) -> Result<InventoryPermit<'_>, VerificationFailure> {
        let finished = self.uncongested.notified();
        let calls = 1 + u32::from(profile);
        let first = {
            let mut demand = self.demand.lock().expect("inventory demand");
            if demand.active >= MAX_INVENTORY {
                drop(demand);
                return Err(capacity_failure());
            }
            if demand.active == 0 {
                demand.peak = 0;
                demand.next = None;
                if !demand.interactive() {
                    demand.interactive_until = None;
                }
            }
            demand.active += 1;
            demand.calls += calls;
            let weight = if demand.interactive_until.is_none() {
                2 * demand.active as u32
            } else if demand.calls == demand.active as u32 {
                // Once the profiles have cleared, reserve only a small batch
                // for controls. Excess reads use the shorter ordinary window.
                demand.calls + demand.calls.saturating_sub(SMALL_BATCH)
            } else {
                demand.calls
            };
            demand.peak = demand.peak.max(weight);
            demand.active == 1 && !demand.interactive()
        };
        let permit = InventoryPermit { gate: self, calls };
        if !first || profile {
            let start = Instant::now();
            tokio::select! {
                _ = expedited.notified() => {},
                _ = async {
                    // A profile spends two issuer calls. A slightly earlier
                    // arrival on each replica must not outrun a control wave.
                    if first {
                        tokio::time::sleep(PROFILE_GATHER).await;
                        if !self.demand.lock().expect("inventory demand").interactive() {
                            return;
                        }
                    }
                    let _ = tokio::time::timeout(GATHER, finished).await;
                    let release = {
                        let mut demand = self.demand.lock().expect("inventory demand");
                        // A small batch on every replica still shares the issuer
                        // with controls, even when no read needs a profile.
                        let mixed_wave = demand.active > 1 && demand.interactive();
                        if !mixed_wave && demand.calls <= SMALL_BATCH && demand.next.is_none() {
                            return;
                        }
                        let now = Instant::now();
                        let earliest = demand.interactive_until.unwrap_or(now);
                        // A follow-up already behind the control window need
                        // not pay for it again. Budget actual issuer calls.
                        let reserved = if profile || demand.next.is_none_or(|at| at < earliest) {
                            earliest.saturating_duration_since(start).max(GATHER)
                        } else {
                            GATHER
                        };
                        let window = MAX_DELAY.saturating_sub(reserved);
                        let cap = Duration::from_millis(if mixed_wave { 300 } else { 220 });
                        let gap = (window / demand.peak).min(cap);
                        // Once a control has joined the burst, charge the current
                        // read before the next one, even after the control ends.
                        let end = demand.next.unwrap_or(now + gap).max(now);
                        let booked = if demand.interactive_until.is_some() { calls } else { 0 };
                        // A saturated mixed batch reserves two calls per leader.
                        // Keep that spacing until the pending dual checks clear.
                        let active = demand.active as u32;
                        let cost = if demand.interactive_until.is_none() && active > SMALL_BATCH && demand.calls > active {
                            2
                        } else {
                            calls
                        };
                        let at = (end + gap * (cost - booked)).max(earliest).min(start + MAX_DELAY);
                        demand.next = Some(at + gap * booked);
                        at
                    };
                    tokio::time::sleep_until(release).await;
                } => {},
            }
        }
        Ok(permit)
    }
}

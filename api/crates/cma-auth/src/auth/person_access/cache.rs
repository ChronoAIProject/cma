//! Last definite answer for this server's application. No personal information is stored.
use std::{
    sync::{Arc, Mutex, OnceLock},
    time::Duration,
};
use tokio::{task::JoinHandle, time::Instant};

#[cfg(test)]
use crate::person_access::may_ask;
use crate::{
    access_offer::{offer_step, OfferEvent, OfferStep},
    auth::AuthState,
    person_access::{FetchAnswer, OfferState},
};

struct Worker(JoinHandle<()>);

impl Drop for Worker {
    // formal: no decision — Abort the owned task when the server releases it.
    fn drop(&mut self) {
        self.0.abort();
    }
}

#[derive(Default)]
pub(in crate::auth) struct Cache {
    #[cfg(test)]
    pub(super) samples: std::sync::atomic::AtomicUsize,
    last: Mutex<Option<(OfferState, Instant)>>,
    worker: OnceLock<Worker>,
}

impl Cache {
    #[cfg(test)]
    pub(super) fn worker(&self) -> tokio::task::AbortHandle {
        self.worker.get().unwrap().0.abort_handle()
    }

    // formal: core — Pass a missing or unreadable observation as absence and preserve monotonic age. | access_offer::offer_step
    fn read(&self) -> (OfferState, u128) {
        #[cfg(test)]
        self.samples
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let entry = self
            .last
            .lock()
            .ok()
            .and_then(|entry| *entry)
            .map(|(state, at)| (state, at.elapsed().as_nanos()));
        let OfferStep::Snapshot(state, age) = offer_step(OfferEvent::Read(entry)) else {
            return (OfferState::Unknown, 0);
        };
        (state, age)
    }

    // formal: core — Only a recent explicit refusal suppresses renewal or a new binding. | access_offer::offer_step
    pub(in crate::auth) fn off(&self) -> bool {
        let (state, age_ns) = self.read();
        offer_step(OfferEvent::Off { state, age_ns }) == OfferStep::Permit
    }

    // formal: core — Replace the observation and its time together only under a healthy lock. | access_offer::offer_step
    pub(super) fn record(&self, state: OfferState) {
        let entry = self.last.lock();
        let action = offer_step(OfferEvent::Write {
            locked: entry.is_ok(),
            state,
        });
        if let (OfferStep::Record(next), Ok(mut entry)) = (action, entry) {
            *entry = Some((next, Instant::now()));
        }
    }

    // formal: core — Remember only definite application answers. | access_offer::offer_step
    pub(in crate::auth) fn observe(&self, answer: FetchAnswer) {
        if let OfferStep::Record(state) = offer_step(OfferEvent::Finished {
            answer: Some(answer),
            unused: false,
        }) {
            self.record(state);
        }
    }
}

impl AuthState {
    // formal: core — Ordinary calls require provider mode and a recent affirmative answer. | access_offer::offer_step
    pub fn key_access_offered(&self) -> bool {
        let (state, age_ns) = self.access_offer.read();
        offer_step(OfferEvent::Ordinary {
            provider: self.requires_credential(),
            state,
            age_ns,
        }) == OfferStep::Permit
    }

    // formal: core — Forward the same application refusal used for handle renewal. | access_offer::offer_step
    pub fn key_access_off(&self) -> bool {
        self.access_offer.off()
    }

    /// Start the application-only question once, independently of foreground admission.
    // formal: blocked — Register one worker, ask immediately, schedule from each round start and cancel on drop. | async, HTTP and timer | Decided by access_offer::offer_step. | auth::person_access::tests::availability_tests::one_server_probes_immediately_then_once_per_round_even_after_a_fault
    pub fn start_access_probe(self: &Arc<Self>) {
        if offer_step(OfferEvent::Start {
            provider: self.requires_credential(),
        }) != OfferStep::Permit
        {
            return;
        }
        self.access_offer.worker.get_or_init(|| {
            let server = Arc::downgrade(self);
            Worker(tokio::spawn(async move {
                while let Some(auth) = server.upgrade() {
                    let sample = uuid::Uuid::new_v4().as_bytes()[0];
                    let ms = match offer_step(OfferEvent::Interval(sample)) {
                        OfferStep::SleepMillis(ms) => ms,
                        _ => 300_000,
                    };
                    let next = Instant::now() + Duration::from_millis(ms);
                    auth.refresh_access_offer().await;
                    drop(auth);
                    tokio::time::sleep_until(next).await;
                }
            }))
        });
    }
}

#[cfg(test)]
#[path = "cache_tests.rs"]
mod tests;

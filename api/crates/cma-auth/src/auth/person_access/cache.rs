//! Last definite answer for this server's application. No personal information is stored.
use std::{
    sync::{Arc, Mutex, OnceLock},
    time::Duration,
};
use tokio::{task::JoinHandle, time::Instant};

use crate::{
    auth::AuthState,
    person_access::{may_ask, FetchAnswer, OfferState, OFFER_LIFETIME_NS},
};

#[derive(Default)]
pub(in crate::auth) struct Cache {
    #[cfg(test)]
    pub(super) samples: std::sync::atomic::AtomicUsize,
    last: Mutex<Option<(OfferState, Instant)>>,
    worker: OnceLock<JoinHandle<()>>,
}

impl Cache {
    #[cfg(test)]
    pub(super) fn worker(&self) -> tokio::task::AbortHandle {
        self.worker.get().unwrap().abort_handle()
    }

    // formal: no decision — Capture the monotonic age with nanosecond resolution.
    fn read(&self) -> (OfferState, u128) {
        #[cfg(test)]
        self.samples
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.last
            .lock()
            .ok()
            .and_then(|entry| *entry)
            .map(|(state, at)| (state, at.elapsed().as_nanos()))
            .unwrap_or((OfferState::Unknown, 0))
    }

    // formal: core — Use the same two-round lifetime for an explicit refusal. | person_access::may_ask
    pub(in crate::auth) fn off(&self) -> bool {
        let (state, age) = self.read();
        state == OfferState::Off && age <= OFFER_LIFETIME_NS
    }

    // formal: no decision — Replace one definite answer and its timestamp together.
    pub(super) fn record(&self, state: OfferState) {
        if let Ok(mut entry) = self.last.lock() {
            *entry = Some((state, Instant::now()));
        }
    }

    // formal: core — Only a complete binding or a provider-wide refusal updates the server's answer. | person_access::fetch_answer
    pub(in crate::auth) fn observe(&self, answer: FetchAnswer) {
        match answer {
            FetchAnswer::Fetched => self.record(OfferState::Offered),
            FetchAnswer::NotOffered | FetchAnswer::NotKnown => self.record(OfferState::Off),
            _ => {}
        }
    }
}

impl Drop for Cache {
    // formal: no decision — Cancel the sleeping worker when its server is released.
    fn drop(&mut self) {
        if let Some(task) = self.worker.take() {
            task.abort();
        }
    }
}

impl AuthState {
    // formal: core — Ordinary calls require a recent affirmative answer on this server. | person_access::may_ask
    pub fn key_access_offered(&self) -> bool {
        let (state, age) = self.access_offer.read();
        self.requires_credential() && may_ask(state, age)
    }

    // formal: core — A definite refusal overrides an earlier key confirmation. | person_access::may_ask
    pub fn key_access_off(&self) -> bool {
        self.access_offer.off()
    }

    /// Start the application-only question once, independently of foreground admission.
    // formal: no decision — Schedule the first round immediately and shorten each five-minute interval by up to five seconds.
    pub fn start_access_probe(self: &Arc<Self>) {
        if !self.requires_credential() {
            return;
        }
        self.access_offer.worker.get_or_init(|| {
            let server = Arc::downgrade(self);
            tokio::spawn(async move {
                while let Some(auth) = server.upgrade() {
                    let jitter = uuid::Uuid::new_v4().as_bytes()[0] as u64 * 19;
                    let next = Instant::now() + Duration::from_millis(300_000 - jitter);
                    auth.refresh_access_offer().await;
                    drop(auth);
                    tokio::time::sleep_until(next).await;
                }
            })
        });
    }
}

#[cfg(test)]
#[path = "cache_tests.rs"]
mod tests;

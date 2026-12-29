//! Bounded local credits prepaid against an authoritative rate limiter.

use std::{collections::HashMap, sync::Arc, sync::Mutex, time::Duration};
use tokio::{sync::Mutex as AsyncMutex, time::Instant};

const LEASE_DURATION: Duration = Duration::from_secs(90);
const MAX_KEYS: usize = 16_384;

pub use crate::rules::LeaseRefusal as Refusal;

pub enum LeaseEvent {
    Charged,
    Leased,
    Refused,
    Unavailable,
    Discarded(u64),
}

#[async_trait::async_trait]
pub trait Charge: Send + Sync {
    type Error;

    async fn charge(&self, key: &str, limit: u32, tokens: u32) -> Result<Option<u64>, Self::Error>;
}

struct Lease {
    remaining: u32,
    expires: Instant,
    window_started: Instant,
    arrivals: u32,
    previous_arrivals: u32,
}

impl Lease {
    // formal: no decision — Construct the empty lease at the supplied clock reading.
    fn new(now: Instant) -> Self {
        Self {
            remaining: 0,
            expires: now + LEASE_DURATION,
            window_started: now,
            arrivals: 0,
            previous_arrivals: 0,
        }
    }

    // formal: blocked — Sample the clock and carry out the observed lease transition under its lock. | lease_batch_charges_literal_token_counts
    fn observe(&mut self, now: Instant, observe: fn(LeaseEvent)) {
        let observation = crate::rules::lease_observation(
            now.duration_since(self.window_started).as_nanos(),
            now.checked_duration_since(self.expires)
                .map(|elapsed| elapsed.as_nanos()),
            self.arrivals,
            self.previous_arrivals,
        );
        if observation.rotate {
            self.window_started = now;
        }
        self.previous_arrivals = observation.history;
        self.arrivals = observation.arrivals;
        if observation.discard {
            self.discard(observe);
        }
    }

    // formal: blocked — Emit the checked discarded balance, then install the new balance under the lease lock. | lease_batch_charges_literal_token_counts
    fn discard(&mut self, observe: fn(LeaseEvent)) {
        let (discarded, balance) = crate::rules::discard_plan(self.remaining);
        observe(LeaseEvent::Discarded(discarded));
        self.remaining = balance;
    }

    // formal: core — Compute the batch from prior arrivals and current demand. | rules::lease_batch
    fn size(&self, limit: u32, in_flight: u32) -> u32 {
        crate::rules::lease_batch(limit, self.previous_arrivals, in_flight)
    }
}

struct Table {
    entries: HashMap<String, Arc<AsyncMutex<Lease>>>,
    next_cleanup: Instant,
}

pub struct LeaseTable {
    table: Mutex<Table>,
    capacity: usize,
    observe: fn(LeaseEvent),
}

impl Default for LeaseTable {
    // formal: no decision — Construct a table with an observer that discards events.
    fn default() -> Self {
        Self::with_observer(|_| {})
    }
}

impl LeaseTable {
    /// Observe local credit usage without changing the authoritative charge.
    // formal: no decision — Construct a table with the default capacity and supplied observation sink.
    pub fn with_observer(observe: fn(LeaseEvent)) -> Self {
        Self::new(MAX_KEYS, observe)
    }

    // formal: no decision — Initialize an empty table with the specified capacity and observation sink.
    fn new(capacity: usize, observe: fn(LeaseEvent)) -> Self {
        Self {
            table: Mutex::new(Table {
                entries: HashMap::new(),
                next_cleanup: Instant::now(),
            }),
            capacity,
            observe,
        }
    }

    // formal: blocked — Share and reclaim an entry only when expiry and ownership allow it. The lock and reference-count invariants are open. | lease_batch_charges_literal_token_counts
    fn entry(&self, key: &str) -> Option<Arc<AsyncMutex<Lease>>> {
        let now = Instant::now();
        let mut table = self.table.lock().expect("lease table lock poisoned");
        if let Some(entry) = table.entries.get(key) {
            return Some(entry.clone());
        }
        // Reclaim idle expired keys on insertion, at most once a second.
        // A caller's Arc also protects entries awaiting their per-key lock:
        // eviction must never create a second concurrent charge for that key.
        if now >= table.next_cleanup {
            table.entries.retain(|_, entry| {
                if Arc::strong_count(entry) == 1 {
                    if let Ok(mut lease) = entry.try_lock() {
                        if now >= lease.expires {
                            lease.discard(self.observe);
                            return false;
                        }
                    }
                }
                true
            });
            table.next_cleanup = now + Duration::from_secs(1);
        }
        if table.entries.len() >= self.capacity {
            return None;
        }
        let entry = Arc::new(AsyncMutex::new(Lease::new(now)));
        table.entries.insert(key.to_owned(), entry.clone());
        Some(entry)
    }

    // formal: blocked — Admit and emit the exact outcome. The asynchronous lease transition remains open. | lease_batch_charges_literal_token_counts
    pub async fn check(&self, store: &impl Charge, key: &str, limit: u32) -> Result<(), Refusal> {
        let outcome = self.authorize(store, key, limit).await;
        (self.observe)(match &outcome {
            Ok(true) => LeaseEvent::Charged,
            Ok(false) => LeaseEvent::Leased,
            Err(Refusal::Limited(_)) => LeaseEvent::Refused,
            Err(Refusal::Unavailable) => LeaseEvent::Unavailable,
        });
        outcome.map(|_| ())
    }

    // formal: blocked — Spend a current credit or prepay a batch with single-charge fallback. The asynchronous lease transition remains open. | lease_batch_charges_literal_token_counts
    async fn authorize(&self, store: &impl Charge, key: &str, limit: u32) -> Result<bool, Refusal> {
        let Some(entry) = self.entry(key) else {
            charge(store, key, limit, 1).await?;
            return Ok(true);
        };
        let mut lease = entry.lock().await;
        let started = Instant::now();
        lease.observe(started, self.observe);
        if let Some(balance) = crate::rules::spend_credit(lease.remaining) {
            lease.remaining = balance;
            return Ok(false);
        }
        let in_flight = Arc::strong_count(&entry).saturating_sub(1) as u32;
        let mut tokens = lease.size(limit, in_flight);
        let outcome = charge(store, key, limit, tokens).await;
        if crate::rules::retry_limited_batch(tokens, &outcome) {
            // Preserve the exact single-request result and Retry-After near the limit.
            tokens = 1;
            charge(store, key, limit, tokens).await?;
        } else {
            outcome?;
        }
        lease.remaining = crate::rules::confirmed_balance(tokens);
        // Include Mongo wait in the lifetime. Cancelling an ambiguous charge
        // can waste prepayment, but it must never mint local credits.
        lease.expires = started + LEASE_DURATION;
        Ok(true)
    }
}

// formal: blocked — Distinguish limited and unavailable authoritative outcomes. The trait boundary is open. | lease_batch_charges_literal_token_counts
async fn charge(store: &impl Charge, key: &str, limit: u32, tokens: u32) -> Result<(), Refusal> {
    crate::rules::charge_outcome(store.charge(key, limit, tokens).await.ok())
}

#[cfg(feature = "test-support")]
impl LeaseTable {
    #[doc(hidden)]
    pub fn is_empty_for_test(&self) -> bool {
        self.table.lock().unwrap().entries.is_empty()
    }

    #[doc(hidden)]
    pub async fn remaining_for_test(&self, key: &str) -> u32 {
        self.entry(key).unwrap().lock().await.remaining
    }

    #[doc(hidden)]
    pub async fn set_previous_arrivals_for_test(&self, key: &str, count: u32) {
        self.entry(key).unwrap().lock().await.previous_arrivals = count;
    }
}

#[cfg(test)]
#[path = "lease_tests.rs"]
mod tests;

//! Bounded local credits prepaid against an authoritative rate limiter.

use std::{collections::HashMap, sync::Arc, sync::Mutex, time::Duration};
use tokio::{sync::Mutex as AsyncMutex, time::Instant};

const LEASE_DURATION: Duration = Duration::from_secs(90);
const MAX_KEYS: usize = 16_384;

use crate::rules::{lease_capacity_available, lease_entry, LeaseEntry, LeaseWindow, LocalCharge};
pub use crate::rules::{LeaseEvent, LeaseRefusal as Refusal};

/// Start the shared charge only after the local budget accepts the request.
// formal: blocked — Rust Future polling executes the shared charge only when the verified local charge plan accepts. | local_refusal_does_not_start_the_shared_charge
pub async fn charge_after_local(
    local: Result<(), u64>,
    shared: impl std::future::Future<Output = Result<(), Refusal>>,
) -> Result<(), Refusal> {
    match crate::rules::local_charge(local) {
        LocalCharge::Continue => shared.await,
        LocalCharge::Refuse(wait) => Err(Refusal::Limited(wait)),
    }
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
    window: LeaseWindow,
}

impl Lease {
    // formal: no decision — Construct the empty lease at the supplied clock reading.
    fn new(now: Instant) -> Self {
        Self {
            remaining: 0,
            expires: now + LEASE_DURATION,
            window_started: now,
            window: LeaseWindow {
                arrivals: 0,
                previous_arrivals: 0,
            },
        }
    }

    // formal: blocked — Tokio Instant arithmetic supplies elapsed time and expiry to the checked lease window transition. | lease_batch_charges_literal_token_counts
    fn observe(&mut self, now: Instant, observe: fn(LeaseEvent)) {
        let observation = crate::rules::lease_observation(
            now.duration_since(self.window_started).as_nanos(),
            now.checked_duration_since(self.expires)
                .map(|elapsed| elapsed.as_nanos()),
            &self.window,
        );
        if observation.rotate {
            self.window_started = now;
        }
        self.window = observation.window;
        if observation.discard {
            self.discard(observe);
        }
    }

    // formal: blocked — Call the supplied fn(LeaseEvent) before installing the checked post-discard balance. | lease_batch_charges_literal_token_counts
    fn discard(&mut self, observe: fn(LeaseEvent)) {
        let (discarded, balance) = crate::rules::discard_plan(self.remaining);
        observe(LeaseEvent::Discarded(discarded));
        self.remaining = balance;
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

    // formal: blocked — Tokio Instant, Arc and Mutex supply eligibility facts. HashMap::retain applies checked eviction before checking capacity on the remaining entries. | lease::tests::full_table_uses_exact_charges_and_reclaims_only_idle_expired_entries
    fn entry(&self, key: &str) -> Option<Arc<AsyncMutex<Lease>>> {
        let now = Instant::now();
        let mut table = self.table.lock().expect("lease table lock poisoned");
        // Reclaim idle expired keys on insertion, at most once a second.
        // A caller's Arc also protects entries awaiting their per-key lock:
        // eviction must never create a second concurrent charge for that key.
        match lease_entry(table.entries.get(key), now >= table.next_cleanup) {
            LeaseEntry::Existing(entry) => return Some(entry.clone()),
            LeaseEntry::Cleanup => {
                table.entries.retain(|_, entry| {
                    let owners = Arc::strong_count(entry);
                    if owners != 1 {
                        return true;
                    }
                    if let Ok(mut lease) = entry.try_lock() {
                        if crate::rules::lease_evictable(owners, Some(now >= lease.expires)) {
                            lease.discard(self.observe);
                            return false;
                        }
                    }
                    true
                });
                table.next_cleanup = now + Duration::from_secs(1);
            }
            LeaseEntry::Vacant => {}
        }
        if !lease_capacity_available(table.entries.len(), self.capacity) {
            return None;
        }
        let entry = Arc::new(AsyncMutex::new(Lease::new(now)));
        table.entries.insert(key.to_owned(), entry.clone());
        Some(entry)
    }

    // formal: blocked — The async lease authorization result drives the checked event mapping. The caller-supplied fn(LeaseEvent) emits it. | lease_batch_charges_literal_token_counts
    pub async fn check(&self, store: &impl Charge, key: &str, limit: u32) -> Result<(), Refusal> {
        let outcome = self.authorize(store, key, limit).await;
        (self.observe)(crate::rules::lease_event(&outcome));
        outcome.map(|_| ())
    }

    // formal: blocked — Await the Charge port and turn the checked pre-charge clock sample into a Tokio Instant deadline. | lease_batch_charges_literal_token_counts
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
        let mut planned =
            crate::rules::prepare_lease_charge(key, limit, &lease.window, in_flight, started);
        let outcome = charge(store, planned.key, planned.limit, planned.tokens).await;
        if crate::rules::retry_limited_batch(planned.tokens, &outcome) {
            // Preserve the exact single-request result and Retry-After near the limit.
            planned = crate::rules::single_lease_charge(planned);
            charge(store, planned.key, planned.limit, planned.tokens).await?;
        } else {
            outcome?;
        }
        let (remaining, started) = crate::rules::lease_refill_plan(planned);
        lease.remaining = remaining;
        // Include Mongo wait in the lifetime. Cancelling an ambiguous charge
        // can waste prepayment, but it must never mint local credits.
        lease.expires = started + LEASE_DURATION;
        Ok(true)
    }
}

// formal: blocked — The async Charge port supplies delay and availability to the checked charge outcome. | lease_batch_charges_literal_token_counts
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
        self.entry(key)
            .unwrap()
            .lock()
            .await
            .window
            .previous_arrivals = count;
    }
}

#[cfg(test)]
#[path = "lease_tests.rs"]
mod tests;

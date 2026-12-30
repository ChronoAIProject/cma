use std::{
    collections::HashMap,
    hash::Hash,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use crate::rules::WindowRelease;

struct Usage<K> {
    window: u64,
    keys: HashMap<K, u32>,
}

/// Local reservations for a caller-supplied window and quota.
pub struct WindowQuota<K> {
    usage: Mutex<Usage<K>>,
}

impl<K> Default for WindowQuota<K> {
    // formal: no decision — Create an empty local counter.
    fn default() -> Self {
        Self {
            usage: Mutex::new(Usage {
                window: 0,
                keys: HashMap::new(),
            }),
        }
    }
}

impl<K> WindowQuota<K> {
    // formal: blocked — std Mutex provides the exclusive usage frame, including after poison. | window_reservations_are_keyed_and_expire_together
    fn lock(&self) -> MutexGuard<'_, Usage<K>> {
        self.usage.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl<K: Eq + Hash + Clone> WindowQuota<K> {
    /// Reserve one unit until the caller commits or drops the reservation.
    // formal: blocked — std Mutex and HashMap apply the checked reset and reservation count to the requested key. | window_reservations_are_keyed_and_expire_together
    pub fn reserve(
        self: &Arc<Self>,
        key: K,
        window: u64,
        limit: u32,
    ) -> Option<WindowReservation<K>> {
        let mut usage = self.lock();
        let current = usage.keys.get(&key).copied().unwrap_or(0);
        let plan = crate::rules::window_reservation(usage.window, window, current, limit);
        if let Some(next_window) = plan.reset {
            usage.window = next_window;
            usage.keys.clear();
        }
        let used = usage.keys.entry(key.clone()).or_default();
        *used = plan.count?;
        Some(WindowReservation {
            quota: self.clone(),
            key,
            window,
            active: true,
        })
    }
}

pub struct WindowReservation<K: Eq + Hash> {
    quota: Arc<WindowQuota<K>>,
    key: K,
    window: u64,
    active: bool,
}

impl<K: Eq + Hash> WindowReservation<K> {
    /// Keep the charge for the rest of its window.
    // formal: no decision — Disarm the reservation's drop without changing its charge.
    pub fn commit(mut self) {
        self.active = false;
    }
}

impl<K: Eq + Hash> Drop for WindowReservation<K> {
    // formal: blocked — Rust Drop, std Mutex and HashMap apply the checked release plan to the reserved key. | window_reservations_are_keyed_and_expire_together
    fn drop(&mut self) {
        if !self.active {
            return;
        }
        let mut usage = self.quota.lock();
        let count = usage.keys.get(&self.key).copied();
        match crate::rules::window_release(self.window, usage.window, count) {
            WindowRelease::Keep => {}
            WindowRelease::Remove => {
                debug_assert_eq!(count, Some(1), "a reservation is released at most once");
                usage.keys.remove(&self.key);
            }
            WindowRelease::Replace(count) => {
                *usage.keys.get_mut(&self.key).expect("a counted key exists") = count;
            }
        }
    }
}

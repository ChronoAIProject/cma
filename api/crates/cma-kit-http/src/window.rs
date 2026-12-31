use std::{
    collections::HashMap,
    hash::Hash,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use crate::rules::{self, WindowRelease};

struct Usage<K> {
    window: u64,
    keys: HashMap<K, u32>,
}

/// Local reservations for a caller-supplied window and quota.
pub struct WindowQuota<K> {
    usage: Mutex<Usage<K>>,
}

impl<K> Default for WindowQuota<K> {
    // formal: core — Start with the checked window number and empty counts. | rules::initial_quota_window
    fn default() -> Self {
        Self {
            usage: Mutex::new(Usage {
                window: rules::initial_quota_window(),
                keys: HashMap::new(),
            }),
        }
    }
}

impl<K> WindowQuota<K> {
    // formal: core — Keep the original lock guard and recover its contents if poisoned. | rules::window_lock
    fn lock(&self) -> MutexGuard<'_, Usage<K>> {
        let observation = self.usage.lock();
        if rules::window_lock(&observation) {
            observation.unwrap_or_else(PoisonError::into_inner)
        } else {
            observation.unwrap()
        }
    }
}

impl<K: Eq + Hash + Clone> WindowQuota<K> {
    /// Reserve one unit until the caller commits or drops the reservation.
    // formal: core — Apply the checked reset and count to the requested key while holding the map lock. | rules::window_reservation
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
    // formal: core — Drop a live reservation with the checked release target and plan for its original window and key. | rules::window_release
    fn drop(&mut self) {
        let Some((key, reserved)) =
            crate::rules::window_drop_target(self.active, &self.key, self.window)
        else {
            return;
        };
        let mut usage = self.quota.lock();
        let count = usage.keys.get(key).copied();
        match crate::rules::window_release(reserved, usage.window, count) {
            WindowRelease::Keep => {}
            WindowRelease::Remove => {
                debug_assert_eq!(count, Some(1), "a reservation is released at most once");
                usage.keys.remove(key);
            }
            WindowRelease::Replace(count) => {
                *usage.keys.get_mut(key).expect("a counted key exists") = count;
            }
        }
    }
}

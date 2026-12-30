use std::{
    collections::BTreeMap,
    sync::Mutex,
    time::{Duration, Instant},
};

use crate::rules::{self, CooldownPlan};

#[derive(Debug, PartialEq, Eq)]
pub enum CooldownRefusal {
    Limited(u64),
    Capacity,
}

/// Per-key cooldowns with independent slots and a shared key cap.
pub struct Cooldowns<K, const SLOTS: usize> {
    capacity: usize,
    entries: Mutex<BTreeMap<K, [Instant; SLOTS]>>,
}

impl<K: Ord, const SLOTS: usize> Cooldowns<K, SLOTS> {
    // formal: no decision — Allocate the empty map with the supplied capacity.
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity,
            entries: Mutex::new(BTreeMap::new()),
        }
    }

    /// Count stored keys, including any awaiting expiry cleanup.
    // formal: no decision — Read the stored key count under its lock.
    pub fn entry_count(&self) -> usize {
        self.entries.lock().unwrap().len()
    }

    // formal: blocked — std Instant, Mutex and BTreeMap supply the deadline and entry facts to the checked cooldown and retention decisions. | cooldowns_retain_live_slots_within_the_key_limit
    pub fn hold(
        &self,
        key: K,
        slot: usize,
        now: Instant,
        provisional: Duration,
    ) -> Result<(), CooldownRefusal> {
        if !rules::valid_stage(slot, SLOTS, 1) {
            return Err(CooldownRefusal::Capacity);
        }
        let mut entries = self.entries.lock().unwrap();
        entries.retain(|_, deadlines| {
            let live = deadlines.map(|deadline| deadline > now);
            rules::keep_caller(&live, SLOTS)
        });
        let existing = entries.get(&key);
        let seconds = existing.and_then(|deadlines| {
            let deadline = deadlines[slot];
            (deadline > now).then(|| deadline.duration_since(now).as_secs())
        });
        match rules::cooldown_plan(seconds, existing.is_some(), entries.len(), self.capacity) {
            CooldownPlan::Limited(seconds) => Err(CooldownRefusal::Limited(seconds)),
            CooldownPlan::Capacity => Err(CooldownRefusal::Capacity),
            CooldownPlan::Hold => {
                entries.entry(key).or_insert([now; SLOTS])[slot] = now + provisional;
                Ok(())
            }
        }
    }

    /// Set the deadline only while the original key is still present.
    // formal: blocked — std Mutex and BTreeMap supply the existing key. The checked slot guard precedes sampling the caller's deadline. | cooldowns_retain_live_slots_within_the_key_limit
    pub fn update(&self, key: &K, slot: usize, deadline: impl FnOnce() -> Instant) {
        let mut entries = self.entries.lock().unwrap();
        if !rules::valid_stage(slot, SLOTS, 1) {
            return;
        }
        if let Some(current) = entries.get_mut(key) {
            current[slot] = deadline();
        }
    }
}

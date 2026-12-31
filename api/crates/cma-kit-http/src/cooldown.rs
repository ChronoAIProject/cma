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
    // formal: core — Set up the empty map with the supplied capacity. | rules::cooldown_size
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: rules::cooldown_size(capacity),
            entries: Mutex::new(BTreeMap::new()),
        }
    }

    /// Count stored keys, including any awaiting expiry cleanup.
    // formal: core — Report the complete stored key count from the locked map. | rules::cooldown_size
    pub fn entry_count(&self) -> usize {
        let entries = self.entries.lock().unwrap();
        let observed = BTreeMap::len(&entries);
        rules::cooldown_size(observed)
    }

    // formal: core — Apply the checked cooldown plan to the original key and slot under the map lock. | rules::cooldown_plan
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
            let live = deadlines.map(|deadline| remaining(deadline, now).is_some());
            rules::keep_caller(&live, SLOTS)
        });
        let existing = entries.get(&key);
        let seconds = existing.and_then(|deadlines| remaining(deadlines[slot], now));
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
    // formal: core — Check the slot before looking up the key and sample the deadline for the checked update target. | rules::cooldown_update_target
    pub fn update(&self, key: &K, slot: usize, deadline: impl FnOnce() -> Instant) {
        let mut entries = self.entries.lock().unwrap();
        if !rules::valid_stage(slot, SLOTS, 1) {
            return;
        }
        if let Some((current, slot)) = rules::cooldown_update_target(entries.get_mut(key), slot) {
            current[slot] = deadline();
        }
    }
}

// formal: core — Convert the original Instant sample to the checked cooldown duration. | rules::cooldown_remaining
fn remaining(deadline: Instant, now: Instant) -> Option<u64> {
    let sample = deadline
        .checked_duration_since(now)
        .map(|delay| (delay.as_secs(), delay.subsec_nanos()));
    rules::cooldown_remaining(sample)
}

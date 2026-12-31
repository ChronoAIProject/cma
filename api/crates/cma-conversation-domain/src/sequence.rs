//! Process-local sequence reservation for durable resource logs.

use std::collections::HashMap;
use std::sync::Mutex;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("sequence_spec.rs");

/// Monotonic sequence cursors keyed by opaque resource identity.
#[derive(Debug, Default)]
pub struct Sequences {
    issued: Mutex<HashMap<String, u64>>,
}

impl Sequences {
    /// Issue the next sequence, never below the supplied durable floor.
    // formal: core — Under the resource mutex, write the next reservation into this resource's entry. | sequence::next_log_sequence
    pub fn next(&self, resource_id: &str, durable_floor: u64) -> u64 {
        let mut issued = self.issued.lock().unwrap_or_else(|lock| lock.into_inner());
        let cursor = issued
            .entry(resource_id.to_owned())
            .or_insert(durable_floor);
        *cursor = next_log_sequence(*cursor, durable_floor);
        *cursor
    }

    /// Observe a newly durable tail without moving a newer local reservation backwards.
    // formal: core — Under the resource mutex, merge the durable tail into this resource's entry. | sequence::observe_log_sequence
    pub fn observe(&self, resource_id: &str, durable_tail: u64) -> u64 {
        let mut issued = self.issued.lock().unwrap_or_else(|lock| lock.into_inner());
        let cursor = issued.entry(resource_id.to_owned()).or_default();
        *cursor = observe_log_sequence(*cursor, durable_tail);
        *cursor
    }

    /// Drop process-local state after the durable owner is gone.
    // formal: core — Remove the exact supplied resource key under the sequence mutex. | sequence::forgotten_resource
    pub fn forget(&self, resource_id: &str) {
        let mut issued = self.issued.lock().unwrap_or_else(|lock| lock.into_inner());
        let key = forgotten_resource(resource_id);
        issued.remove(key);
    }
}

// Rule — Issue one above the highest observed sequence or stay at the unsigned limit.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures next_log_sequence_rule(cursor, floor, next)))]
pub fn next_log_sequence(cursor: u64, floor: u64) -> u64 {
    cursor.max(floor).saturating_add(1)
}

// Rule — Observe the least sequence that covers both the issued cursor and durable tail.
#[cfg_attr(verus_keep_ghost, verus_spec(observed => ensures observe_log_sequence_rule(cursor, tail, observed)))]
pub fn observe_log_sequence(cursor: u64, tail: u64) -> u64 {
    cursor.max(tail)
}

// Projection — Use the supplied resource identifier as the sole key for removal.
#[cfg_attr(verus_keep_ghost, verus_spec(key => ensures forgotten_resource_rule(resource_id, key)))]
pub fn forgotten_resource(resource_id: &str) -> &str {
    resource_id
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reservations_are_monotonic_and_resource_scoped() {
        let sequences = Sequences::default();
        assert_eq!(sequences.next("a", 4), 5);
        assert_eq!(sequences.next("a", 2), 6);
        assert_eq!(sequences.observe("a", 10), 10);
        assert_eq!(sequences.next("a", 3), 11);
        assert_eq!(sequences.next("b", 0), 1);
        sequences.forget("a");
        assert_eq!(sequences.next("a", 1), 2);
    }
}

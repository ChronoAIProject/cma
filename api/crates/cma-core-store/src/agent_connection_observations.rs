//! Reuse pure candidate validation only for an identical fresh complete BSON row.
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex,
    },
    time::Duration,
};

use layer2_core::sandbox::store::{AgentConnectionRecoveryCandidate, SandboxStoreError};
use mongodb::bson::RawDocument;
use tokio::time::Instant;

pub mod rules;
use rules::{
    admitted_charge, cache_use, entry_live, observation_reusable, pass_clears, CacheUse, EntrySize,
    MAX_BYTES, MAX_ENTRIES,
};

const MAX_AGE: Duration = Duration::from_secs(30);

struct Entry {
    row: Box<[u8]>,
    candidate: AgentConnectionRecoveryCandidate,
    expires: Instant,
    charge: usize,
}

struct State {
    entries: HashMap<String, Entry>,
    bytes: usize,
}

// Reserve the maximum map once. Charge four bucket footprints per supported
// entry plus allocation slack for owned strings; the payload budget includes
// this conservative metadata reservation even when the map is empty.
const METADATA_BYTES: usize =
    MAX_ENTRIES * (4 * std::mem::size_of::<(String, Entry)>() + 128) + std::mem::size_of::<State>();
const _: () = assert!(METADATA_BYTES < MAX_BYTES);

// formal: core — Measure the time that one entry still has. | Tokio Instant | The subtraction yields zero at and after the end. | agent_connection_observations::rules::entry_live
fn live(entry: &Entry, now: Instant) -> bool {
    entry_live(remaining(entry, now))
}

// formal: blocked — Subtract the current time from the end of one entry. | Tokio Instant | The saturating subtraction yields zero at and after the end. | agent_connection_observations::a_kept_row_ages_out
fn remaining(entry: &Entry, now: Instant) -> u128 {
    entry.expires.saturating_duration_since(now).as_nanos()
}

impl Default for State {
    // formal: blocked — Reserve the whole map once and charge it to the byte budget. | Rust HashMap | The constructor receives the fixed capacity. | agent_connection_observations::a_changed_row_replaces_its_old_entry
    fn default() -> Self {
        Self {
            entries: HashMap::with_capacity(MAX_ENTRIES),
            bytes: METADATA_BYTES,
        }
    }
}

impl State {
    // formal: blocked — Remove one entry and give its exact charge back. | Rust HashMap and metrics recorder | The map returns the removed entry or nothing. | agent_connection_observations::a_changed_row_replaces_its_old_entry
    fn remove(&mut self, id: &str) {
        if let Some(entry) = self.entries.remove(id) {
            self.bytes -= entry.charge;
            metrics::gauge!("cma_agent_discovery_cache_bytes").set(self.bytes as f64);
            metrics::gauge!("cma_agent_discovery_cache_entries").set(self.entries.len() as f64);
        }
    }

    // formal: core — Drop every ended entry and give its exact charge back. | Rust HashMap | Judge each entry by its remaining time. | agent_connection_observations::rules::entry_live
    fn expire(&mut self, now: Instant) {
        let mut ended = Vec::new();
        for (id, entry) in &self.entries {
            if !live(entry, now) {
                ended.push(id.clone());
            }
        }
        for id in ended {
            if let Some(entry) = self.entries.remove(&id) {
                self.bytes -= entry.charge;
            }
        }
    }
}

#[derive(Default)]
pub struct Observations {
    state: Mutex<State>,
    hits: AtomicU64,
    validations: AtomicU64,
}

impl Observations {
    // formal: blocked — Report the present size and start one pass. | Rust Mutex and metrics recorder | The recorder receives both sizes. | agent_connection_observations::an_incomplete_pass_empties_the_cache
    pub fn pass(&self) -> Pass<'_> {
        let state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        metrics::gauge!("cma_agent_discovery_cache_bytes").set(state.bytes as f64);
        metrics::gauge!("cma_agent_discovery_cache_entries").set(state.entries.len() as f64);
        Pass {
            cache: self,
            complete: false,
        }
    }

    // formal: core — Reuse the validated candidate of an identical row, or validate and keep the new one. | Raw BSON, Rust Mutex and HashMap, Tokio Instant and metrics recorder | Borrow the row and its entry; the use and the admission of the row have their own rules. | agent_connection_observations::rules::observation_reusable
    pub fn resolve(
        &self,
        row: &RawDocument,
        validate: impl FnOnce() -> Result<AgentConnectionRecoveryCandidate, SandboxStoreError>,
    ) -> Result<AgentConnectionRecoveryCandidate, SandboxStoreError> {
        let started = std::time::Instant::now();
        let now = Instant::now();
        let id = row.get_str("_id").ok();
        let choice = cache_use(id.map(str::len), row.as_bytes().len());
        if let Some(id) = id.filter(|_| choice != CacheUse::Bypass) {
            let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
            if let Some(entry) = state.entries.get(id) {
                let kept = Some((remaining(entry, now), entry.row.as_ref()));
                if observation_reusable(kept, row.as_bytes(), |kept, row| kept == row) {
                    self.hits.fetch_add(1, Ordering::Relaxed);
                    metrics::counter!("cma_agent_discovery_validation_total", "outcome" => "reused").increment(1);
                    metrics::histogram!("cma_agent_discovery_validation_seconds", "outcome" => "reused")
                        .record(started.elapsed().as_secs_f64());
                    return Ok(entry.candidate.clone());
                }
            }
            // A changed or expired row must not leave an older positive entry
            // available after a failed validation or an oversized replacement.
            state.remove(id);
        }
        self.validations.fetch_add(1, Ordering::Relaxed);
        // read_agent/hydrate/from_agent are pure functions of this entire row.
        // Neither Mongo IO nor decoding runs while holding the cache mutex.
        let result = validate();
        let outcome = if result.is_ok() { "validated" } else { "error" };
        metrics::counter!("cma_agent_discovery_validation_total", "outcome" => outcome)
            .increment(1);
        metrics::histogram!("cma_agent_discovery_validation_seconds", "outcome" => outcome)
            .record(started.elapsed().as_secs_f64());
        let candidate = result?;
        if let Some(id) = id.filter(|_| choice == CacheUse::Keep) {
            let row = row.as_bytes().to_vec().into_boxed_slice();
            let size = EntrySize {
                row: row.len(),
                id: id.len(),
                agent: candidate.agent_id.as_str().len(),
                sandbox: candidate.sandbox_id.as_str().len(),
                conversation: candidate.conversation_id.len(),
            };
            let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
            state.expire(now);
            state.remove(id);
            // Saturation fails open; never evict a live entry to churn through
            // an over-capacity sweep. Entry count also bounds map overhead.
            if let Some(charge) = admitted_charge(state.entries.len(), state.bytes, &size) {
                let entry = Entry {
                    row,
                    candidate: candidate.clone(),
                    expires: now + MAX_AGE,
                    charge,
                };
                state.bytes += charge;
                state.entries.insert(id.to_owned(), entry);
            } else {
                metrics::counter!("cma_agent_discovery_validation_total", "outcome" => "saturated")
                    .increment(1);
            }
            metrics::gauge!("cma_agent_discovery_cache_bytes").set(state.bytes as f64);
            metrics::gauge!("cma_agent_discovery_cache_entries").set(state.entries.len() as f64);
        } else {
            metrics::counter!("cma_agent_discovery_validation_total", "outcome" => "unretained")
                .increment(1);
        }
        Ok(candidate)
    }

    /// The kept entries and their charged bytes.
    // formal: blocked — Read both sizes under one lock. | Rust Mutex | The lock guards both numbers. | agent_connection_observations::a_changed_row_replaces_its_old_entry
    pub fn retained(&self) -> (usize, usize) {
        let state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        (state.entries.len(), state.bytes)
    }

    /// How many rows were validated and how many were reused.
    // formal: blocked — Read both counters. | Rust atomics | Each counter is loaded once. | agent_connection_observations::a_changed_row_replaces_its_old_entry
    pub fn counts(&self) -> (u64, u64) {
        (
            self.validations.load(Ordering::Relaxed),
            self.hits.load(Ordering::Relaxed),
        )
    }

    // formal: blocked — Drop every entry and keep only the reserved map in the budget. | Rust Mutex, HashMap and metrics recorder | The map is emptied under its lock. | agent_connection_observations::an_incomplete_pass_empties_the_cache
    fn clear(&self) {
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        state.entries.clear();
        state.bytes = METADATA_BYTES;
        metrics::gauge!("cma_agent_discovery_cache_bytes").set(state.bytes as f64);
        metrics::gauge!("cma_agent_discovery_cache_entries").set(0);
    }
}

/// Query errors, malformed rows and cancellation all discard reusable state.
pub struct Pass<'a> {
    cache: &'a Observations,
    pub complete: bool,
}
impl Drop for Pass<'_> {
    // formal: core — Empty the cache after an incomplete pass. | Rust Drop | Pass the stored completion. | agent_connection_observations::rules::pass_clears
    fn drop(&mut self) {
        if pass_clears(self.complete) {
            self.cache.clear();
        }
    }
}

#[cfg(test)]
mod tests;

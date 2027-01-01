//! The existing Agent log handles and settings that one application store lends to a call.
use super::{read_observation::ReadPort, SegmentCollections};
use crate::{
    agent_log_storage::{
        scan_telemetry::{cooperative_budget::Policy, Counters},
        INTEGRITY_HASH_BYTES,
    },
    CoreStore,
};
use layer2_core::ids::AgentId;
use mongodb::{bson::Document, Client, Collection, Database};
use std::{
    marker::PhantomData,
    sync::{atomic::AtomicBool, Arc},
};

/// Readers borrow these handles and never open, configure or replace them.
/// `A` is the store of the application, `P` its read accounting.
pub struct AgentLogs<'a, A, P> {
    /// Passed on to the functions that the application hands over.
    pub application: &'a A,
    pub client: &'a Client,
    pub agents: &'a Collection<Document>,
    pub agent_log: &'a Collection<Document>,
    pub segments: &'a SegmentCollections,
    pub source_key_index: &'a AtomicBool,
    pub active_log_proofs: bool,
    /// How a complete scan pauses.
    pub cooperation: Policy,
    /// The totals of the process that runs the scans.
    pub counters: fn() -> Arc<Counters>,
    pub hash_head: fn(&[u8]) -> [u8; INTEGRITY_HASH_BYTES],
    /// Whether the application has selected this Agent for bounded proofs.
    pub bounded: fn(&A, &AgentId) -> bool,
    pub reads: PhantomData<fn() -> P>,
}

/// Lend the log of this application store. A store on another client lends its own handles.
pub type LendLogs<A, P> = for<'a> fn(&'a A) -> AgentLogs<'a, A, P>;

impl<A, P> Clone for AgentLogs<'_, A, P> {
    // formal: no decision — Borrow the same handles again.
    fn clone(&self) -> Self {
        *self
    }
}

impl<A, P> Copy for AgentLogs<'_, A, P> {}

impl<A: Sync, P: ReadPort> AgentLogs<'_, A, P> {
    // formal: no decision — Ask the application with the ID of this Agent.
    pub fn bounded_log_enabled(self, agent_id: &AgentId) -> bool {
        (self.bounded)(self.application, agent_id)
    }
}

// formal: no decision — Open the database of the original Agent log handle on the same client.
pub fn log_database<A, P>(store: AgentLogs<'_, A, P>) -> Database {
    store.client.database(&store.agent_log.namespace().db)
}

// formal: no decision — Open the database of the original Agent handle on the same client.
pub fn agent_database<A, P>(store: AgentLogs<'_, A, P>) -> Database {
    store.client.database(&store.agents.namespace().db)
}

// formal: no decision — Open the core store in the database of the original Agent handle.
pub(crate) fn core_store<A, P>(store: AgentLogs<'_, A, P>) -> CoreStore {
    CoreStore::new(agent_database(store))
}

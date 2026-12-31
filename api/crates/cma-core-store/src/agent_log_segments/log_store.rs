//! The existing Agent log handles and settings one application store supplies.
use super::{read_observation::ReadPort, SegmentCollections};
use crate::CoreStore;
use mongodb::{bson::Document, Client, Collection, Database};
use std::sync::atomic::AtomicBool;

/// Readers borrow these handles and never open, configure or replace them.
pub trait SegmentLogStore: Sync {
    type Reads: ReadPort;

    fn client(&self) -> &Client;
    fn agents(&self) -> &Collection<Document>;
    fn agent_log(&self) -> &Collection<Document>;
    fn segments(&self) -> &SegmentCollections;
    fn source_key_index(&self) -> &AtomicBool;
    fn active_log_proofs(&self) -> bool;
}

// formal: no decision — Open the database of the original Agent log handle on the same client.
pub fn log_database(store: &impl SegmentLogStore) -> Database {
    store.client().database(&store.agent_log().namespace().db)
}

// formal: no decision — Open the database of the original Agent handle on the same client.
pub fn agent_database(store: &impl SegmentLogStore) -> Database {
    store.client().database(&store.agents().namespace().db)
}

// formal: no decision — Open the core store in the database of the original Agent handle.
pub(crate) fn core_store(store: &impl SegmentLogStore) -> CoreStore {
    CoreStore::new(agent_database(store))
}

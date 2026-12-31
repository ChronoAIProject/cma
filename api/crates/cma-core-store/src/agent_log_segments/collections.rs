use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

use cma_kit_mongo::majority_collection;
use mongodb::{bson::Document, Collection, Database};

/// Handles only. Construction never creates collections or changes validators.
#[derive(Clone)]
pub struct SegmentCollections {
    pub heads: Collection<Document>,
    pub seals: Collection<Document>,
    pub publications: Collection<Document>,
    pub projections: Collection<Document>,
    pub evidence: Collection<Document>,
    pub audits: Collection<Document>,
    observed: Arc<AtomicBool>,
}

impl SegmentCollections {
    // formal: blocked — Open each segment collection under its own name with majority reads and writes. | MongoDB driver | The handles are library values. Nothing is created. | agent_log_handles::each_segment_handle_opens_its_own_majority_collection
    pub fn new(database: &Database) -> Self {
        Self {
            heads: majority_collection(database, super::HEADS),
            seals: majority_collection(database, super::SEGMENTS),
            publications: majority_collection(database, super::PUBLICATIONS),
            projections: majority_collection(database, super::PROJECTIONS),
            evidence: majority_collection(database, super::EVIDENCE),
            audits: majority_collection(database, super::AUDITS),
            observed: Arc::new(AtomicBool::new(false)),
        }
    }

    // formal: blocked — Read whether segmented logs were seen. | standard atomics | The flag is library state and all copies share it. | agent_log_handles::all_copies_of_the_handles_share_the_observed_flag
    pub fn observed(&self) -> bool {
        self.observed.load(Ordering::Relaxed)
    }

    // formal: blocked — Remember that segmented logs were seen. | standard atomics | The flag is library state and is never cleared. | agent_log_handles::all_copies_of_the_handles_share_the_observed_flag
    pub fn note_observed(&self) {
        self.observed.store(true, Ordering::Relaxed);
    }
}

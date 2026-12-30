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

    pub fn observed(&self) -> bool {
        self.observed.load(Ordering::Relaxed)
    }

    pub fn note_observed(&self) {
        self.observed.store(true, Ordering::Relaxed);
    }
}

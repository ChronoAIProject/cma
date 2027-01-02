use super::SegmentCollections;
use cma_kit_mongo::majority_collection;
use mongodb::{bson::Document, Collection, Database};

pub mod route;
use route::CollectionRoute;

/// Reuse the existing handles. Only an unlisted name resolves the Agent database.
// formal: core — Resolve the proved route to the original MongoDB handle. | MongoDB driver | Clone the selected cached handle or lazily open the requested majority collection on the Agent database. | agent_log_segments::collection_lookup::route::select
pub fn collection(
    collections: &SegmentCollections,
    name: &str,
    agent_database: impl FnOnce() -> Database,
) -> Collection<Document> {
    match route::select(name) {
        CollectionRoute::Heads => collections.heads.clone(),
        CollectionRoute::Seals => collections.seals.clone(),
        CollectionRoute::Publications => collections.publications.clone(),
        CollectionRoute::Projections => collections.projections.clone(),
        CollectionRoute::Evidence => collections.evidence.clone(),
        CollectionRoute::Audits => collections.audits.clone(),
        CollectionRoute::AgentDatabase => majority_collection(&agent_database(), name),
    }
}

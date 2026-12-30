use cma_core_store::reservation_snapshot_witnesses as core;
use mongodb::bson::Document;

use super::super::super::agent_log_segments;
use super::super::super::sandbox_mongo::AGENT_LOG;

pub(super) use core::sandbox_projection_stage;

// formal: core — Supply the retained collection names to the checked lookup plan. | reservation_snapshot_witnesses::rules::witnesses
pub(super) fn lookup_segmented_evidence(
    pipeline: &mut Vec<Document>,
    active_log_proofs: bool,
    agent_id: &str,
) {
    core::lookup_segmented_evidence(
        pipeline,
        active_log_proofs,
        agent_id,
        agent_log_segments::SEGMENTS,
        AGENT_LOG,
    );
}

#[cfg(test)]
#[path = "snapshot_stages_tests.rs"]
mod tests;

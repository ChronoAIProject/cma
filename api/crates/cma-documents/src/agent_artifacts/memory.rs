use std::collections::HashMap;

use super::*;
use crate::{
    agent_artifact_admission::artifact_capacity_step,
    agent_artifact_store_page::{artifact_page_ordered_prefix, artifact_store_candidate, ArtifactStorePage},
};

// formal: blocked — HashMap::get supplies the retained row. artifact_binding_matches checks the exact retained metadata binding. | agent_artifact_store_page_boundary::retained_artifact_table_returns_only_the_requested_binding_and_lookahead
pub fn artifact_metadata_from_table<A: ArtifactAudit>(
    rows: &HashMap<String, StoredAgentArtifact<A>>,
    binding: &ArtifactBinding,
    id: &str,
) -> Option<StoredAgentArtifactMetadata<A>> {
    rows.get(id)
        .filter(|row| row.binding.matches(binding))
        .map(StoredAgentArtifact::metadata_record)
}

/// Run the insert under the lock that supplied the live snapshot.
// formal: core — Apply the snapshot, exact Agent capacity, content and current authority rules to the original record under the caller's lock. | agent_artifact_admission::artifact_capacity_step
pub fn publish_to_artifact_table<A: ArtifactAccess>(
    rows: &mut HashMap<String, StoredAgentArtifact<A::Audit>>,
    snapshot: &A::Snapshot,
    request: &ArtifactPublication<A>,
) -> Result<StoredAgentArtifact<A::Audit>, A::Error> {
    request.validate_snapshot(snapshot)?;
    let record = request.record();
    if let Some(old) = rows.get(&record.metadata.id) {
        return request.replay(old.clone());
    }
    let agent = record.binding.agent_id.as_str();
    let mut count = 0;
    for retained in rows.values() {
        count = artifact_capacity_step(agent, retained.binding.agent_id.as_str(), count)
            .ok_or_else(|| A::StoreError::from(ArtifactStoreFailure::Capacity))?;
    }
    record.content()?;
    request.require_current()?;
    rows.insert(record.metadata.id.clone(), record.clone());
    Ok(record.clone())
}

// formal: blocked — HashMap::values supplies retained rows. artifact_store_candidate checks custody and the cursor, and artifact_page_ordered_prefix selects the stable lookahead page. | agent_artifact_store_page_boundary::retained_artifact_table_returns_only_the_requested_binding_and_lookahead
pub fn artifact_page_from_table<A: ArtifactAudit>(
    rows: &HashMap<String, StoredAgentArtifact<A>>,
    binding: &ArtifactBinding,
    page: ArtifactStorePage<'_>,
) -> Vec<StoredAgentArtifactMetadata<A>> {
    let retained = rows
        .values()
        .filter(|row| {
            artifact_store_candidate(row.binding.view(), binding.view(), &row.metadata.id, page.cursor)
        })
        .map(|row| (row.metadata.id.as_bytes(), row.metadata_record()))
        .collect();
    artifact_page_ordered_prefix(retained, page.take)
        .into_iter()
        .map(|(_, _, row)| row)
        .collect()
}

// formal: blocked — HashMap::get supplies the retained row. artifact_binding_matches checks the exact binding before copying its retained bytes. | agent_artifact_store_page_boundary::retained_artifact_table_returns_only_the_requested_binding_and_lookahead
pub fn artifact_from_table<A: ArtifactAudit>(
    rows: &HashMap<String, StoredAgentArtifact<A>>,
    binding: &ArtifactBinding,
    id: &str,
) -> Option<StoredAgentArtifact<A>> {
    rows.get(id)
        .filter(|row| row.binding.matches(binding))
        .cloned()
}

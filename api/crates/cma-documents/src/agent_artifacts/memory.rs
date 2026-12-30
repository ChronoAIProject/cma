use std::collections::HashMap;

use super::*;
use crate::{
    agent_artifact_admission::has_artifact_capacity,
    agent_artifact_store_page::{artifact_store_row_matches, ArtifactStorePage},
};

// formal: blocked — HashMap::get supplies the retained row. artifact_binding_matches checks the exact retained metadata binding.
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
pub fn publish_to_artifact_table<A: ArtifactAccess>(
    rows: &mut HashMap<String, StoredAgentArtifact<A::Audit>>,
    snapshot: &A::Snapshot,
    request: &ArtifactPublication<A>,
) -> Result<StoredAgentArtifact<A::Audit>, A::Error> {
    request.validate_snapshot(snapshot)?;
    if let Some(old) = rows.get(&request.record().metadata.id) {
        return request.replay(old.clone());
    }
    let count = rows
        .values()
        .filter(|value| value.binding.agent_id == request.record().binding.agent_id)
        .count();
    if !has_artifact_capacity(count as u64) {
        return Err(A::StoreError::from(ArtifactStoreFailure::Capacity).into());
    }
    request.record().content()?;
    request.require_current()?;
    rows.insert(
        request.record().metadata.id.clone(),
        request.record().clone(),
    );
    Ok(request.record().clone())
}

// formal: blocked — HashMap::values supplies retained rows. The proved page rules bound selection and lookahead before truncation.
pub fn artifact_page_from_table<A: ArtifactAudit>(
    rows: &HashMap<String, StoredAgentArtifact<A>>,
    binding: &ArtifactBinding,
    page: ArtifactStorePage<'_>,
) -> Vec<StoredAgentArtifactMetadata<A>> {
    let mut rows: Vec<_> = rows
        .values()
        .filter(|row| {
            artifact_store_row_matches(row.binding.matches(binding), &row.metadata.id, page.cursor)
        })
        .map(StoredAgentArtifact::metadata_record)
        .collect();
    rows.sort_by(|a, b| a.metadata.id.cmp(&b.metadata.id));
    rows.truncate(page.take);
    rows
}

// formal: blocked — HashMap::get supplies the retained row. artifact_binding_matches checks the exact binding before copying its retained bytes.
pub fn artifact_from_table<A: ArtifactAudit>(
    rows: &HashMap<String, StoredAgentArtifact<A>>,
    binding: &ArtifactBinding,
    id: &str,
) -> Option<StoredAgentArtifact<A>> {
    rows.get(id)
        .filter(|row| row.binding.matches(binding))
        .cloned()
}

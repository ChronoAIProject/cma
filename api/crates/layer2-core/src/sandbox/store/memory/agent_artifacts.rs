use cma_documents::agent_artifact_admission::has_artifact_capacity;
use cma_documents::agent_artifact_store_page::{artifact_store_page, artifact_store_row_matches};

use super::*;
use crate::resource_access::{ResourceAccessError, ResourceAccessStoreError};
use crate::sandbox::agent_artifacts::*;

#[async_trait]
impl AgentArtifactStore for InMemorySandboxStore {
    async fn agent_artifact_metadata(
        &self,
        binding: &ArtifactBinding,
        id: &str,
    ) -> Result<Option<StoredAgentArtifactMetadata>, ResourceAccessStoreError> {
        Ok(self
            .lock()
            .agent_artifacts
            .get(id)
            .filter(|row| &row.binding == binding)
            .map(StoredAgentArtifact::metadata_record))
    }

    async fn publish_artifact(
        &self,
        request: &ArtifactPublication,
    ) -> Result<StoredAgentArtifact, ResourceAccessError> {
        let mut state = self.lock();
        let snapshot = super::resource_access::snapshot(&state, &request.target())?;
        request.validate_snapshot(&snapshot)?;
        if let Some(old) = state.agent_artifacts.get(&request.record().metadata.id) {
            return request.replay(old.clone());
        }
        let count = state
            .agent_artifacts
            .values()
            .filter(|value| value.binding.agent_id == request.record().binding.agent_id)
            .count();
        if !has_artifact_capacity(count as u64) {
            return Err(ResourceAccessStoreError::Capacity.into());
        }
        request.record().content()?;
        request.require_current()?;
        state.agent_artifacts.insert(
            request.record().metadata.id.clone(),
            request.record().clone(),
        );
        Ok(request.record().clone())
    }
    // formal: blocked — The in-memory lock and allocator supply stored rows. Documents gives the exclusive selection and lookahead bound; sorting retains ID order.
    async fn agent_artifacts(
        &self,
        binding: &ArtifactBinding,
        page: &ArtifactPageRequest,
    ) -> Result<Vec<StoredAgentArtifactMetadata>, ResourceAccessStoreError> {
        page.validate()?;
        let page = artifact_store_page(page.limit, page.cursor.as_deref());
        let state = self.lock();
        let mut rows: Vec<_> = state
            .agent_artifacts
            .values()
            .filter(|row| {
                artifact_store_row_matches(&row.binding == binding, &row.metadata.id, page.cursor)
            })
            .map(StoredAgentArtifact::metadata_record)
            .collect();
        rows.sort_by(|a, b| a.metadata.id.cmp(&b.metadata.id));
        rows.truncate(page.take);
        Ok(rows)
    }
    async fn agent_artifact(
        &self,
        binding: &ArtifactBinding,
        id: &str,
    ) -> Result<Option<StoredAgentArtifact>, ResourceAccessStoreError> {
        #[cfg(test)]
        self.artifact_body_reads
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(self
            .lock()
            .agent_artifacts
            .get(id)
            .filter(|row| &row.binding == binding)
            .cloned())
    }
}

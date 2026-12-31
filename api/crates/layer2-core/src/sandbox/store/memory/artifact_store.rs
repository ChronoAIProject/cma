use cma_documents::agent_artifact_store_page::artifact_store_page;
use cma_documents::agent_artifacts::{
    artifact_from_table, artifact_metadata_from_table, artifact_page_from_table,
    publish_to_artifact_table,
};

use super::*;
use crate::resource_access::{
    ResourceAccessError, ResourceAccessService, ResourceAccessStoreError,
};
use crate::sandbox::agent_artifacts::*;

#[async_trait]
impl AgentArtifactStore<ResourceAccessService> for InMemorySandboxStore {
    async fn agent_artifact_metadata(
        &self,
        binding: &ArtifactBinding,
        id: &str,
    ) -> Result<Option<StoredAgentArtifactMetadata>, ResourceAccessStoreError> {
        Ok(artifact_metadata_from_table(
            &self.lock().agent_artifacts,
            binding,
            id,
        ))
    }

    async fn publish_artifact(
        &self,
        request: &ArtifactPublication,
    ) -> Result<StoredAgentArtifact, ResourceAccessError> {
        let mut state = self.lock();
        let snapshot = super::resource_access::snapshot(&state, &request.target())?;
        publish_to_artifact_table(&mut state.agent_artifacts, &snapshot, request)
    }

    async fn agent_artifacts(
        &self,
        binding: &ArtifactBinding,
        page: &ArtifactPageRequest,
    ) -> Result<Vec<StoredAgentArtifactMetadata>, ResourceAccessStoreError> {
        // Preserve the validation before acquiring the read lock.
        page.validate()?;
        let page = artifact_store_page(page.limit, page.cursor.as_deref());
        Ok(artifact_page_from_table(
            &self.lock().agent_artifacts,
            binding,
            page,
        ))
    }

    async fn agent_artifact(
        &self,
        binding: &ArtifactBinding,
        id: &str,
    ) -> Result<Option<StoredAgentArtifact>, ResourceAccessStoreError> {
        #[cfg(test)]
        self.artifact_body_reads
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(artifact_from_table(
            &self.lock().agent_artifacts,
            binding,
            id,
        ))
    }
}

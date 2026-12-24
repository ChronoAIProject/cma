use super::protocol::{sha256, MediaArtifactClaim, MediaContinuationKind};
use layer1_public::rest::binding_media::BindingMediaError;
use layer2_core::{ids::AgentCommandId, sandbox::agent_attachments::AgentAttachment, AgentId};
use serde::{Deserialize, Serialize};

mod to_cma_core_store;
pub(crate) use to_cma_core_store::MediaUploadRecord;

#[async_trait::async_trait]
pub(crate) trait MediaUploadStore: Send + Sync {
    async fn get_media_upload(
        &self,
        id: &str,
    ) -> Result<Option<MediaUploadRecord>, BindingMediaError>;
    async fn reserve_media_upload(
        &self,
        record: &MediaUploadRecord,
    ) -> Result<MediaUploadRecord, BindingMediaError>;
    async fn complete_media_upload(
        &self,
        record: &MediaUploadRecord,
        receipt: &AgentAttachment,
    ) -> Result<MediaUploadRecord, BindingMediaError>;
}

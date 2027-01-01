//! Exact Gateway media artifacts delivered to an already admitted Agent event.
#[doc(hidden)]
pub mod artifact_policy;
mod attachment_path;
#[doc(hidden)]
pub mod attestation_policy;
#[doc(hidden)]
pub mod continuation_policy;
mod media_source_policy;
mod model;
mod parent;
pub mod protocol;
mod source;
mod supplement;
mod upload;
mod upload_intent;
#[doc(hidden)]
pub mod upload_policy;
#[doc(hidden)]
pub use attachment_path::attachment_path;
use crate::agent_command_service::AgentCommandService;
use cma_core_store::agent_command_store::AgentCommandStore;
use layer2_core::{
    resource_access::{CallerContext, ResourceAccessService},
    sandbox::{agent_attachments::AgentAttachmentService, agent_io::AgentCommandAuthorizer},
};
#[doc(hidden)]
pub use media_source_policy::{media_binding_suffix, parent_source_is_valid, source_window_is_current};
pub use model::{MediaUploadRecord, MediaUploadStore};
use std::sync::Arc;
pub use upload::MediaUpload;
#[doc(hidden)]
pub use upload_intent::MediaUploadIntent;
pub struct MediaCaller<'a> {
    pub context: &'a CallerContext,
    pub credential: Option<&'a str>,
}

pub struct MediaPath {
    pub binding_id: String,
    pub conversation_id: String,
    pub event_id: String,
    pub attachment_index: u8,
}

pub struct MediaUploadParams {
    pub name: String,
    pub sha256: String,
    pub gateway_binding_generation: Option<u64>,
    pub event_expires_at: i64,
}

pub struct MediaSupplement {
    pub gateway_binding_generation: Option<u64>,
    pub event_expires_at: i64,
    pub artifact: serde_json::Value,
    pub derived_text: String,
}

#[derive(Debug, Clone, Copy)]
pub enum MediaError {
    RuntimeCapacity(layer2_core::sandbox::RuntimeCapacityError),
    Invalid,
    Forbidden,
    Conflict,
    NotReady,
    NotFound,
    TooLarge,
    Unavailable,
}

// formal: core — Preserve the observed value or project its exact absence reason into the service error. | media_continuations::upload_policy::require_media_evidence
fn require_media_evidence<T>(
    evidence: Option<T>,
    purpose: upload_policy::MediaEvidence,
) -> Result<T, MediaError> {
    use upload_policy::MissingMediaEvidence;
    upload_policy::require_media_evidence(evidence, purpose).map_err(|error| match error {
        MissingMediaEvidence::NotFound => MediaError::NotFound,
        MissingMediaEvidence::Unavailable => MediaError::Unavailable,
        MissingMediaEvidence::NotReady => MediaError::NotReady,
        MissingMediaEvidence::Forbidden => MediaError::Forbidden,
    })
}

pub struct MediaContinuations {
    commands: Arc<AgentCommandService>,
    store: Arc<dyn AgentCommandStore>,
    uploads: Arc<dyn MediaUploadStore>,
    access: Arc<ResourceAccessService>,
    authority: Arc<dyn AgentCommandAuthorizer>,
    attachments: Arc<AgentAttachmentService>,
    client: reqwest::Client,
    gateway: url::Url,
}
impl MediaContinuations {
    // formal: core — Parse the Gateway URL and apply the exact allowed-origin rule before building the client. | media_continuations::attestation_policy::gateway_origin_is_allowed
    pub fn new(
        commands: Arc<AgentCommandService>,
        store: Arc<dyn AgentCommandStore>,
        uploads: Arc<dyn MediaUploadStore>,
        access: Arc<ResourceAccessService>,
        authority: Arc<dyn AgentCommandAuthorizer>,
        attachments: Arc<AgentAttachmentService>,
        gateway: &str,
    ) -> Result<Arc<Self>, String> {
        let mut gateway = url::Url::parse(gateway).map_err(|_| "invalid Gateway origin")?;
        if !attestation_policy::gateway_origin_is_allowed(
            gateway.scheme(),
            gateway.username(),
            gateway.password().is_some(),
            gateway.query().is_some(),
            gateway.fragment().is_some(),
        ) {
            return Err("invalid Gateway origin".into());
        }
        gateway.set_path("/v1/event-attestations");
        let client = cma_kit_http::outgoing::no_redirect_client()
            .timeout(std::time::Duration::from_secs(5))
            .build()
            .map_err(|_| "Gateway client unavailable")?;
        Ok(Arc::new(Self {
            commands,
            store,
            uploads,
            access,
            authority,
            attachments,
            client,
            gateway,
        }))
    }
}

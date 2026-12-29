//! Exact Gateway media artifacts delivered to an already admitted Agent event.
mod attachment_path;
#[doc(hidden)]
pub mod attestation_policy;
mod media_source_policy;
mod model;
mod parent;
pub mod protocol;
mod source;
mod supplement;
mod upload;
mod upload_intent;
#[doc(hidden)]
pub use attachment_path::attachment_path;
use layer2_core::{
    resource_access::{CallerContext, ResourceAccessService},
    sandbox::{
        agent_attachments::AgentAttachmentService,
        agent_io::{AgentCommandAuthorizer, AgentCommandService, AgentCommandStore},
    },
};
#[doc(hidden)]
pub use media_source_policy::{parent_source_is_valid, source_window_is_current};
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
        if !matches!(gateway.scheme(), "http" | "https")
            || !gateway.username().is_empty()
            || gateway.password().is_some()
            || gateway.query().is_some()
            || gateway.fragment().is_some()
        {
            return Err("invalid Gateway origin".into());
        }
        gateway.set_path("/v1/event-attestations");
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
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

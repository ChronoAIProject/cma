//! Project public binding-media calls into the conversation service.

use std::sync::Arc;

use cma_conversation_service::agent_command_service::AgentCommandService;
use cma_conversation_service::media_continuations::{
    MediaCaller, MediaError, MediaPath, MediaSupplement, MediaUpload, MediaUploadParams,
};
use cma_core_store::agent_command_store::AgentCommandStore;
use layer1_public::{
    rest::binding_media::{
        BindingMediaError, BindingMediaPath, BindingMediaService, BindingMediaSupplement,
        BindingMediaUpload, BindingMediaUploadParams,
    },
    AuthenticatedResourceCaller,
};
use layer2_core::{
    resource_access::ResourceAccessService,
    sandbox::{
        agent_attachments::{AgentAttachment, AgentAttachmentService},
        agent_io::{
            AgentCommandAuthorizer, AgentCommandEnvelope, AgentResponseReading,
            CommandAuthorizationError, CommandSourceGuard,
        },
    },
};

pub(crate) use cma_conversation_service::media_continuations::{
    protocol, MediaUploadRecord, MediaUploadStore,
};

pub(crate) struct MediaContinuations(
    Arc<cma_conversation_service::media_continuations::MediaContinuations>,
);

impl MediaContinuations {
    // formal: open — Compose the service with the supplied Agent Manager ports and HTTP client. | media_service_composition
    pub(crate) fn new(
        commands: Arc<AgentCommandService>,
        store: Arc<dyn AgentCommandStore>,
        uploads: Arc<dyn MediaUploadStore>,
        access: Arc<ResourceAccessService>,
        authority: Arc<dyn AgentCommandAuthorizer>,
        attachments: Arc<AgentAttachmentService>,
        gateway: &str,
    ) -> Result<Arc<Self>, String> {
        cma_conversation_service::media_continuations::MediaContinuations::new(
            commands,
            store,
            uploads,
            access,
            authority,
            attachments,
            gateway,
        )
        .map(|service| Arc::new(Self(service)))
    }
}

struct PreparedUpload(MediaUpload);

#[async_trait::async_trait]
impl BindingMediaUpload for PreparedUpload {
    // formal: open — Await the service write and transfer its typed result to the public route. | media_upload_projection
    async fn upload(self: Box<Self>, bytes: Vec<u8>) -> Result<AgentAttachment, BindingMediaError> {
        self.0.upload(bytes).await.map_err(project_error)
    }
}

#[async_trait::async_trait]
impl BindingMediaService for MediaContinuations {
    // formal: open — Transfer the authenticated caller and event path to the asynchronous service. | media_attachment_projection
    async fn attachment(
        &self,
        caller: AuthenticatedResourceCaller,
        path: BindingMediaPath,
    ) -> Result<AgentAttachment, BindingMediaError> {
        self.0
            .attachment(project_caller(&caller), project_path(path))
            .await
            .map_err(project_error)
    }

    // formal: open — Transfer upload admission fields and return the service's bound upload handle. | media_preparation_projection
    async fn prepare_upload(
        self: Arc<Self>,
        caller: AuthenticatedResourceCaller,
        path: BindingMediaPath,
        params: BindingMediaUploadParams,
        media_type: String,
        size_bytes: u64,
    ) -> Result<Box<dyn BindingMediaUpload>, BindingMediaError> {
        let BindingMediaUploadParams {
            name,
            sha256,
            gateway_binding_generation,
            event_expires_at,
        } = params;
        let upload = self
            .0
            .clone()
            .prepare_upload(
                project_caller(&caller),
                project_path(path),
                MediaUploadParams {
                    name,
                    sha256,
                    gateway_binding_generation,
                    event_expires_at,
                },
                media_type,
                size_bytes,
            )
            .await
            .map_err(project_error)?;
        Ok(Box::new(PreparedUpload(upload)))
    }

    // formal: open — Decode at the public route and transfer the original immutable supplement fields. | media_supplement_projection
    async fn supplement(
        &self,
        caller: AuthenticatedResourceCaller,
        path: BindingMediaPath,
        body: BindingMediaSupplement,
    ) -> Result<AgentResponseReading, BindingMediaError> {
        let BindingMediaSupplement {
            gateway_binding_generation,
            event_expires_at,
            artifact,
            derived_text,
        } = body;
        self.0
            .supplement(
                project_caller(&caller),
                project_path(path),
                MediaSupplement {
                    gateway_binding_generation,
                    event_expires_at,
                    artifact,
                    derived_text,
                },
            )
            .await
            .map_err(project_error)
    }
}

#[async_trait::async_trait]
impl CommandSourceGuard for MediaContinuations {
    // formal: open — Delegate to the original source guard with the same command envelope. | media_source_projection
    async fn check(&self, command: &AgentCommandEnvelope) -> Result<(), CommandAuthorizationError> {
        self.0.check(command).await
    }
}

// formal: open — Borrow the public caller context and the credential's exposed value. | media_caller_fields
fn project_caller(caller: &AuthenticatedResourceCaller) -> MediaCaller<'_> {
    MediaCaller {
        context: &caller.context,
        credential: caller
            .credential
            .as_ref()
            .map(|credential| credential.value()),
    }
}

// formal: open — Transfer the four path fields between the public route and the service. | media_path_fields
fn project_path(path: BindingMediaPath) -> MediaPath {
    let BindingMediaPath {
        binding_id,
        conversation_id,
        event_id,
        attachment_index,
    } = path;
    MediaPath {
        binding_id,
        conversation_id,
        event_id,
        attachment_index,
    }
}

// formal: open — Map the legacy public error type and retain the capacity payload verbatim. | media_error_projection
fn project_error(error: MediaError) -> BindingMediaError {
    match error {
        MediaError::RuntimeCapacity(capacity) => BindingMediaError::RuntimeCapacity(capacity),
        MediaError::Invalid => BindingMediaError::Invalid,
        MediaError::Forbidden => BindingMediaError::Forbidden,
        MediaError::Conflict => BindingMediaError::Conflict,
        MediaError::NotReady => BindingMediaError::NotReady,
        MediaError::NotFound => BindingMediaError::NotFound,
        MediaError::TooLarge => BindingMediaError::TooLarge,
        MediaError::Unavailable => BindingMediaError::Unavailable,
    }
}

#[cfg(test)]
#[path = "media_continuations_protocol_tests.rs"]
mod protocol_tests;

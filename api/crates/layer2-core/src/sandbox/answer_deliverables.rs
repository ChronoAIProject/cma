use cma_documents::{deliverable_reference as types, media};
mod runtime;
mod task_receipts;
pub use types::{
    AnswerDeliverable, AnswerDeliverableReading, AnswerDeliverables, DeliverableDescription,
    DeliverableReference, DeliverableResource, DeliverableStatus,
};

use super::agent_filesystem::{AgentFileError, AgentFileService};
use super::{agent_artifacts::AgentArtifactService, AgentReadError, AgentReadService};
use crate::document_artifacts::{DocumentError, DocumentService};
use crate::resource_access::{CallerContext, ResourceAccessError};
use crate::{AgentId, Caller};
use cma_documents::deliverable_integrity::{
    deliverable_length_agrees, deliverable_media_agrees, deliverable_metadata_agrees,
    deliverable_payload_agrees, DeliverableIdentity,
};
use cma_documents::deliverable_lookup::first_matching_reference;
use cma_documents::deliverable_read_target::{
    deliverable_file_read_limit, deliverable_receipt_path_agrees, deliverable_revision_cursor,
    deliverable_revision_index,
};
use cma_documents::deliverable_status::{
    deliverable_read_status, deliverable_revision_status, ObservedDeliverableFailure,
};
use std::sync::Arc;

pub struct DeliverableAccess<'a> {
    pub caller: &'a Caller,
    pub context: Option<&'a CallerContext>,
    pub credential: Option<&'a str>,
    pub document_token: Option<&'a str>,
}

#[derive(Debug, thiserror::Error)]
pub enum DeliverableError {
    #[error(transparent)]
    Answer(#[from] AgentReadError),
    #[error(transparent)]
    Artifact(#[from] ResourceAccessError),
    #[error(transparent)]
    Document(#[from] DocumentError),
    #[error(transparent)]
    File(#[from] AgentFileError),
    #[error("This resource capability is unavailable")]
    Unavailable,
    #[error("Invalid deliverable reference")]
    Invalid,
    #[error("Deliverable is not part of this final answer")]
    NotFound,
    #[error("Deliverable bytes differ from the referenced version")]
    Changed,
}

impl From<types::InvalidDeliverableReference> for DeliverableError {
    // formal: no decision — Convert the reference codec's single refusal to the existing service error.
    fn from(_: types::InvalidDeliverableReference) -> Self {
        Self::Invalid
    }
}

pub struct AnswerDeliverableService {
    reads: Arc<AgentReadService>,
    artifacts: Arc<AgentArtifactService>,
    documents: Option<Arc<DocumentService>>,
    files: Option<Arc<AgentFileService>>,
    task_store: Option<Arc<dyn super::store::AgentStore>>,
}

struct VerifiedContent {
    bytes: Vec<u8>,
    status: DeliverableStatus,
    native_media_type: Option<&'static str>,
}

impl AnswerDeliverableService {
    pub fn new(reads: Arc<AgentReadService>, artifacts: Arc<AgentArtifactService>) -> Arc<Self> {
        Arc::new(Self {
            reads,
            artifacts,
            documents: None,
            files: None,
            task_store: None,
        })
    }

    pub fn with_documents(self: &Arc<Self>, documents: Arc<DocumentService>) -> Arc<Self> {
        Arc::new(Self {
            reads: self.reads.clone(),
            artifacts: self.artifacts.clone(),
            documents: Some(documents),
            files: self.files.clone(),
            task_store: self.task_store.clone(),
        })
    }

    pub fn with_files(self: &Arc<Self>, files: Arc<AgentFileService>) -> Arc<Self> {
        Arc::new(Self {
            reads: self.reads.clone(),
            artifacts: self.artifacts.clone(),
            documents: self.documents.clone(),
            files: Some(files),
            task_store: self.task_store.clone(),
        })
    }

    pub fn with_task_store(
        self: &Arc<Self>,
        store: Arc<dyn super::store::AgentStore>,
    ) -> Arc<Self> {
        Arc::new(Self {
            reads: self.reads.clone(),
            artifacts: self.artifacts.clone(),
            documents: self.documents.clone(),
            files: self.files.clone(),
            task_store: Some(store),
        })
    }

    pub async fn describe(
        &self,
        access: &DeliverableAccess<'_>,
        agent: &AgentId,
        resource: DeliverableResource,
    ) -> Result<DeliverableDescription, DeliverableError> {
        self.reads.read(access.caller, agent).await?;
        let reference = match &resource {
            DeliverableResource::LiveFile { path } => {
                let (receipt, bytes) = self
                    .file(access, agent, path, layer3_adapter::MAX_AGENT_FILE_BYTES)
                    .await?;
                let media_type = media::verified(path, &bytes).into();
                DeliverableReference {
                    agent_id: agent.clone(),
                    name: types::file_name(path.rsplit('/').next().unwrap_or("deliverable")),
                    resource,
                    media_type,
                    size_bytes: receipt.size_bytes,
                    sha256: receipt.sha256,
                }
            }
            DeliverableResource::AgentArtifact { id } => {
                let (metadata, _) = self
                    .artifacts
                    .read(access.caller, access.context, access.credential, agent, id)
                    .await?;
                DeliverableReference {
                    agent_id: agent.clone(),
                    resource,
                    name: metadata.name,
                    media_type: metadata.media_type,
                    size_bytes: metadata.size_bytes,
                    sha256: metadata.sha256,
                }
            }
            DeliverableResource::Document { id, revision } => {
                let after =
                    deliverable_revision_cursor(*revision).ok_or(DeliverableError::Invalid)?;
                let documents = self
                    .documents
                    .as_ref()
                    .ok_or(DeliverableError::Unavailable)?;
                let mut rows = documents
                    .revisions(access.caller, id, access.document_token, after, 1)
                    .await?
                    .items;
                let index = deliverable_revision_index(&rows, *revision)
                    .ok_or(DeliverableError::NotFound)?;
                let metadata = rows.swap_remove(index);
                DeliverableReference {
                    agent_id: agent.clone(),
                    resource,
                    name: format!("{}.md", types::file_name(&metadata.title)),
                    media_type: "text/markdown".into(),
                    size_bytes: metadata.size_bytes,
                    sha256: metadata.sha256,
                }
            }
        };
        self.bytes(access, agent, &reference).await?;
        Ok(DeliverableDescription {
            marker: reference.marker()?,
            reference,
        })
    }

    pub async fn list(
        &self,
        access: &DeliverableAccess<'_>,
        agent: &AgentId,
        answer: u64,
    ) -> Result<AnswerDeliverables, DeliverableError> {
        let (reading, references) = self.references(access, agent, answer).await?;
        let turn_sequence = reading.turn_sequence;
        let mut items = Vec::new();
        for reference in references {
            let status = status(self.metadata(access, agent, &reference).await);
            items.push(AnswerDeliverable {
                id: reference.id()?,
                reference,
                status,
            });
        }
        self.reads.validate_final_answer(&reading).await?;
        Ok(AnswerDeliverables {
            agent_id: agent.clone(),
            answer_id: format!("event:{answer}"),
            turn_sequence,
            items,
        })
    }

    pub async fn inspect(
        &self,
        access: &DeliverableAccess<'_>,
        agent: &AgentId,
        answer: u64,
        delivery: &str,
    ) -> Result<AnswerDeliverable, DeliverableError> {
        Ok(self
            .read_item(access, agent, answer, delivery, true)
            .await?
            .item)
    }

    // formal: blocked — The final-answer and artifact/file ports are awaited. The proved lookup selects the earliest matching encoded delivery ID before reading bytes.
    pub async fn read_item(
        &self,
        access: &DeliverableAccess<'_>,
        agent: &AgentId,
        answer: u64,
        delivery: &str,
        verify: bool,
    ) -> Result<AnswerDeliverableReading, DeliverableError> {
        let (reading, references) = self.references(access, agent, answer).await?;
        let reference = lookup_reference(references, delivery)?;
        let status = status(if verify {
            self.bytes(access, agent, &reference)
                .await
                .map(|content| content.status)
        } else {
            self.metadata(access, agent, &reference).await
        });
        self.reads.validate_final_answer(&reading).await?;
        Ok(AnswerDeliverableReading {
            agent_id: agent.clone(),
            answer_id: format!("event:{answer}"),
            turn_sequence: reading.turn_sequence,
            item: AnswerDeliverable {
                id: reference.id()?,
                reference,
                status,
            },
        })
    }

    async fn metadata(
        &self,
        access: &DeliverableAccess<'_>,
        agent: &AgentId,
        reference: &DeliverableReference,
    ) -> Result<DeliverableStatus, DeliverableError> {
        let (name, media_type, size_bytes, sha256, status) = match &reference.resource {
            DeliverableResource::LiveFile { path } => {
                self.files
                    .as_ref()
                    .ok_or(DeliverableError::Unavailable)?
                    .check_read(
                        access.caller,
                        access.context,
                        access.credential,
                        agent,
                        path,
                    )
                    .await?;
                return Ok(DeliverableStatus::Unchecked);
            }
            DeliverableResource::AgentArtifact { id } => {
                let metadata = self
                    .artifacts
                    .metadata(access.caller, access.context, access.credential, agent, id)
                    .await?;
                (
                    metadata.name,
                    metadata.media_type,
                    metadata.size_bytes,
                    metadata.sha256,
                    DeliverableStatus::Ready,
                )
            }
            DeliverableResource::Document { id, revision } => {
                let documents = self
                    .documents
                    .as_ref()
                    .ok_or(DeliverableError::Unavailable)?;
                let after =
                    deliverable_revision_cursor(*revision).ok_or(DeliverableError::Invalid)?;
                let mut rows = documents
                    .revisions(access.caller, id, access.document_token, after, 1)
                    .await?
                    .items;
                let index = deliverable_revision_index(&rows, *revision)
                    .ok_or(DeliverableError::NotFound)?;
                let metadata = rows.swap_remove(index);
                let current = documents
                    .read(access.caller, id, access.document_token)
                    .await?;
                let status = deliverable_revision_status(current.source_revision, *revision);
                (
                    format!("{}.md", types::file_name(&metadata.title)),
                    "text/markdown".into(),
                    metadata.size_bytes,
                    metadata.sha256,
                    status,
                )
            }
        };
        if !deliverable_metadata_agrees(
            DeliverableIdentity {
                name: &reference.name,
                media_type: &reference.media_type,
                size_bytes: reference.size_bytes,
                sha256: &reference.sha256,
            },
            DeliverableIdentity {
                name: &name,
                media_type: &media_type,
                size_bytes,
                sha256: &sha256,
            },
        ) {
            return Err(DeliverableError::Changed);
        }
        Ok(status)
    }

    // formal: blocked — The final-answer and artifact/file ports are awaited. Documents selects the first matching reference before the verified content read.
    pub async fn download(
        &self,
        access: &DeliverableAccess<'_>,
        agent: &AgentId,
        answer: u64,
        delivery: &str,
    ) -> Result<(DeliverableReference, Vec<u8>), DeliverableError> {
        let (reading, references) = self.references(access, agent, answer).await?;
        let mut reference = lookup_reference(references, delivery)?;
        let content = self.bytes(access, agent, &reference).await?;
        if let Some(media_type) = content.native_media_type {
            reference.media_type = media_type.into();
        }
        self.reads.validate_final_answer(&reading).await?;
        Ok((reference, content.bytes))
    }

    async fn references(
        &self,
        access: &DeliverableAccess<'_>,
        agent: &AgentId,
        answer: u64,
    ) -> Result<
        (
            super::agent_reads::AgentFinalAnswer,
            Vec<DeliverableReference>,
        ),
        DeliverableError,
    > {
        let reading = self
            .reads
            .final_answer(
                access.caller,
                access.context,
                access.credential,
                agent,
                answer,
            )
            .await?;
        let references = types::references(&reading.message.content, agent)?;
        Ok((reading, references))
    }

    async fn bytes(
        &self,
        access: &DeliverableAccess<'_>,
        agent: &AgentId,
        reference: &DeliverableReference,
    ) -> Result<VerifiedContent, DeliverableError> {
        let (bytes, status) = match &reference.resource {
            DeliverableResource::LiveFile { path } => {
                let (_, bytes) = self
                    .file(
                        access,
                        agent,
                        path,
                        deliverable_file_read_limit(reference.size_bytes),
                    )
                    .await
                    .map_err(|error| match error {
                        DeliverableError::File(AgentFileError::TooLarge) => {
                            DeliverableError::Changed
                        }
                        error => error,
                    })?;
                (bytes, DeliverableStatus::Ready)
            }
            DeliverableResource::AgentArtifact { id } => {
                let (_, bytes) = self
                    .artifacts
                    .read(access.caller, access.context, access.credential, agent, id)
                    .await?;
                (bytes, DeliverableStatus::Ready)
            }
            DeliverableResource::Document { id, revision } => {
                let documents = self
                    .documents
                    .as_ref()
                    .ok_or(DeliverableError::Unavailable)?;
                let source = documents
                    .source(access.caller, id, access.document_token, Some(*revision))
                    .await?;
                let current = documents
                    .read(access.caller, id, access.document_token)
                    .await?;
                let status = deliverable_revision_status(current.source_revision, *revision);
                (source.markdown.into_bytes(), status)
            }
        };
        if !deliverable_length_agrees(reference.size_bytes, bytes.len() as u64)
            || !deliverable_payload_agrees(
                &reference.sha256,
                &crate::document_artifacts::digest(&bytes),
            )
        {
            return Err(DeliverableError::Changed);
        }
        let native_media_type = if let DeliverableResource::LiveFile { path } = &reference.resource
        {
            let verified = media::verified(path, &bytes);
            if !deliverable_media_agrees(&reference.media_type, verified) {
                return Err(DeliverableError::Changed);
            }
            Some(verified)
        } else {
            None
        };
        Ok(VerifiedContent {
            bytes,
            status,
            native_media_type,
        })
    }

    async fn file(
        &self,
        access: &DeliverableAccess<'_>,
        agent: &AgentId,
        path: &str,
        max_bytes: u64,
    ) -> Result<(layer3_adapter::AgentFileReadReceipt, Vec<u8>), DeliverableError> {
        let files = self.files.as_ref().ok_or(DeliverableError::Unavailable)?;
        let receipt = files
            .read(
                access.caller,
                access.context,
                access.credential,
                agent,
                path,
                max_bytes,
            )
            .await?;
        if !deliverable_receipt_path_agrees(path, &receipt.path) {
            return Err(DeliverableError::Invalid);
        }
        let bytes = receipt
            .content()
            .map_err(layer3_adapter::AdapterError::from)
            .map_err(AgentFileError::from)?;
        Ok((receipt, bytes))
    }
}

// formal: blocked — DeliverableReference::id serializes and hashes each observed reference.
// Documents selects the first matching index before the temporary list is dropped.
fn lookup_reference(
    mut references: Vec<DeliverableReference>,
    delivery: &str,
) -> Result<DeliverableReference, DeliverableError> {
    let index = first_matching_reference(references.len(), |index| {
        references[index].id().is_ok_and(|id| id == delivery)
    })
    .ok_or(DeliverableError::NotFound)?;
    Ok(references.swap_remove(index))
}

// formal: blocked — Layer 2 reader errors expose file and resource-access failure variants. Documents maps the observed variant to the public status.
fn status(result: Result<DeliverableStatus, DeliverableError>) -> DeliverableStatus {
    use crate::resource_access::AccessError;
    use ObservedDeliverableFailure::*;
    deliverable_read_status(result.map_err(|error| match error {
        DeliverableError::Changed => ContentChanged,
        DeliverableError::File(AgentFileError::NotFound) => FileMissing,
        DeliverableError::File(AgentFileError::TooLarge) => FileTooLarge,
        DeliverableError::File(AgentFileError::NotReady) => FileNotReady,
        DeliverableError::File(AgentFileError::Access(ResourceAccessError::Access(
            AccessError::NotFound | AccessError::Forbidden,
        ))) => FileAccessRefused,
        DeliverableError::Document(DocumentError::NotFound) => DocumentMissing,
        DeliverableError::Artifact(ResourceAccessError::Access(
            AccessError::NotFound | AccessError::Forbidden,
        )) => ArtifactAccessRefused,
        _ => Other,
    }))
}

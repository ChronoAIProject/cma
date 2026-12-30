use crate::{deliverable_reference as types, media};
mod ports;
mod runtime;
mod task_receipts;
pub use ports::*;
pub use runtime::{
    DeliverableRuntimeAuth, DeliverableRuntimeLineage, DeliverableRuntimeRefusal,
    DeliverableRuntimeRequester,
};
pub use task_receipts::{
    DeliverableTask, DeliverableTaskAgent, DeliverableTaskSave, DeliverableTaskStore,
};
pub use types::{
    AnswerDeliverable, AnswerDeliverableReading, AnswerDeliverables, DeliverableDescription,
    DeliverableReference, DeliverableResource, DeliverableStatus,
};

use crate::agent_artifacts::{AgentArtifactService, ArtifactAccess};
use crate::document_artifacts::{DocumentError, DocumentService};

use crate::deliverable_integrity::{
    deliverable_length_agrees, deliverable_media_agrees, deliverable_metadata_agrees,
    deliverable_payload_agrees, DeliverableIdentity,
};
use crate::deliverable_lookup::first_matching_reference;
use crate::deliverable_read_target::{
    deliverable_file_read_limit, deliverable_receipt_path_agrees, deliverable_revision_cursor,
    deliverable_revision_index,
};
use crate::deliverable_status::{
    deliverable_read_status, deliverable_revision_status, ObservedDeliverableFailure,
};
use cma_types::AgentId;
use std::sync::Arc;

pub struct AnswerDeliverableService<P: DeliverablePorts> {
    reads: Arc<P::Reads>,
    artifacts: Arc<AgentArtifactService<P::Artifacts>>,
    documents: Option<Arc<DocumentService>>,
    files: Option<Arc<P::Files>>,
    task_store: Option<Arc<P::Tasks>>,
}

struct VerifiedContent {
    bytes: Vec<u8>,
    status: DeliverableStatus,
    native_media_type: Option<&'static str>,
}

impl<P: DeliverablePorts> AnswerDeliverableService<P> {
    pub fn new(
        reads: Arc<P::Reads>,
        artifacts: Arc<AgentArtifactService<P::Artifacts>>,
    ) -> Arc<Self> {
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

    pub fn with_files(self: &Arc<Self>, files: Arc<P::Files>) -> Arc<Self> {
        Arc::new(Self {
            reads: self.reads.clone(),
            artifacts: self.artifacts.clone(),
            documents: self.documents.clone(),
            files: Some(files),
            task_store: self.task_store.clone(),
        })
    }

    pub fn with_task_store(self: &Arc<Self>, store: Arc<P::Tasks>) -> Arc<Self> {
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
        access: &DeliverableAccess<'_, Context<P>>,
        agent: &AgentId,
        resource: DeliverableResource,
    ) -> Result<DeliverableDescription, Error<P>> {
        self.reads
            .check_agent(access.caller, agent)
            .await
            .map_err(DeliverableError::Answer)?;
        let reference = match &resource {
            DeliverableResource::LiveFile { path } => {
                let (size_bytes, sha256, bytes) = self
                    .file(
                        access,
                        agent,
                        path,
                        cma_runtime_wire::agent_filesystem::MAX_AGENT_FILE_BYTES,
                    )
                    .await?;
                let media_type = media::verified(path, &bytes).into();
                DeliverableReference {
                    agent_id: agent.clone(),
                    name: types::file_name(path.rsplit('/').next().unwrap_or("deliverable")),
                    resource,
                    media_type,
                    size_bytes,
                    sha256,
                }
            }
            DeliverableResource::AgentArtifact { id } => {
                let (metadata, _) = self
                    .artifacts
                    .read(access.caller, access.context, access.credential, agent, id)
                    .await
                    .map_err(DeliverableError::Artifact)?;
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
        access: &DeliverableAccess<'_, Context<P>>,
        agent: &AgentId,
        answer: u64,
    ) -> Result<AnswerDeliverables, Error<P>> {
        let (reading, references) = self.references(access, agent, answer).await?;
        let turn_sequence = self.reads.answer_turn(&reading);
        let mut items = Vec::new();
        for reference in references {
            let status = status::<P>(self.metadata(access, agent, &reference).await);
            items.push(AnswerDeliverable {
                id: reference.id()?,
                reference,
                status,
            });
        }
        self.reads
            .validate_final_answer(&reading)
            .await
            .map_err(DeliverableError::Answer)?;
        Ok(AnswerDeliverables {
            agent_id: agent.clone(),
            answer_id: format!("event:{answer}"),
            turn_sequence,
            items,
        })
    }

    pub async fn inspect(
        &self,
        access: &DeliverableAccess<'_, Context<P>>,
        agent: &AgentId,
        answer: u64,
        delivery: &str,
    ) -> Result<AnswerDeliverable, Error<P>> {
        Ok(self
            .read_item(access, agent, answer, delivery, true)
            .await?
            .item)
    }

    // formal: blocked — The final-answer and artifact/file ports are awaited. The proved lookup selects the earliest matching encoded delivery ID before reading bytes.
    pub async fn read_item(
        &self,
        access: &DeliverableAccess<'_, Context<P>>,
        agent: &AgentId,
        answer: u64,
        delivery: &str,
        verify: bool,
    ) -> Result<AnswerDeliverableReading, Error<P>> {
        let (reading, references) = self.references(access, agent, answer).await?;
        let reference = lookup_reference::<P>(references, delivery)?;
        let status = status::<P>(if verify {
            self.bytes(access, agent, &reference)
                .await
                .map(|content| content.status)
        } else {
            self.metadata(access, agent, &reference).await
        });
        self.reads
            .validate_final_answer(&reading)
            .await
            .map_err(DeliverableError::Answer)?;
        Ok(AnswerDeliverableReading {
            agent_id: agent.clone(),
            answer_id: format!("event:{answer}"),
            turn_sequence: self.reads.answer_turn(&reading),
            item: AnswerDeliverable {
                id: reference.id()?,
                reference,
                status,
            },
        })
    }

    async fn metadata(
        &self,
        access: &DeliverableAccess<'_, Context<P>>,
        agent: &AgentId,
        reference: &DeliverableReference,
    ) -> Result<DeliverableStatus, Error<P>> {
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
                    .await
                    .map_err(DeliverableError::File)?;
                return Ok(DeliverableStatus::Unchecked);
            }
            DeliverableResource::AgentArtifact { id } => {
                let metadata = self
                    .artifacts
                    .metadata(access.caller, access.context, access.credential, agent, id)
                    .await
                    .map_err(DeliverableError::Artifact)?;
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
        access: &DeliverableAccess<'_, Context<P>>,
        agent: &AgentId,
        answer: u64,
        delivery: &str,
    ) -> Result<(DeliverableReference, Vec<u8>), Error<P>> {
        let (reading, references) = self.references(access, agent, answer).await?;
        let mut reference = lookup_reference::<P>(references, delivery)?;
        let content = self.bytes(access, agent, &reference).await?;
        if let Some(media_type) = content.native_media_type {
            reference.media_type = media_type.into();
        }
        self.reads
            .validate_final_answer(&reading)
            .await
            .map_err(DeliverableError::Answer)?;
        Ok((reference, content.bytes))
    }

    async fn references(
        &self,
        access: &DeliverableAccess<'_, Context<P>>,
        agent: &AgentId,
        answer: u64,
    ) -> Result<
        (
            <P::Reads as DeliverableAnswerReads<Context<P>>>::Answer,
            Vec<DeliverableReference>,
        ),
        Error<P>,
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
            .await
            .map_err(DeliverableError::Answer)?;
        let references = types::references(self.reads.answer_content(&reading), agent)?;
        Ok((reading, references))
    }

    async fn bytes(
        &self,
        access: &DeliverableAccess<'_, Context<P>>,
        agent: &AgentId,
        reference: &DeliverableReference,
    ) -> Result<VerifiedContent, Error<P>> {
        let (bytes, status) = match &reference.resource {
            DeliverableResource::LiveFile { path } => {
                let (_, _, bytes) = self
                    .file(
                        access,
                        agent,
                        path,
                        deliverable_file_read_limit(reference.size_bytes),
                    )
                    .await
                    .map_err(|error| match error {
                        DeliverableError::File(ref error)
                            if P::file_failure(error)
                                == ObservedDeliverableFailure::FileTooLarge =>
                        {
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
                    .await
                    .map_err(DeliverableError::Artifact)?;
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
        access: &DeliverableAccess<'_, Context<P>>,
        agent: &AgentId,
        path: &str,
        max_bytes: u64,
    ) -> Result<(u64, String, Vec<u8>), Error<P>> {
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
            .await
            .map_err(DeliverableError::File)?;
        let (actual_path, size_bytes, sha256) = files.receipt(&receipt);
        if !deliverable_receipt_path_agrees(path, actual_path) {
            return Err(DeliverableError::Invalid);
        }
        let bytes = files.content(&receipt).map_err(DeliverableError::File)?;
        Ok((size_bytes, sha256.into(), bytes))
    }
}

// formal: blocked — DeliverableReference::id serializes and hashes each observed reference.
// Documents selects the first matching index before the temporary list is dropped.
fn lookup_reference<P: DeliverablePorts>(
    mut references: Vec<DeliverableReference>,
    delivery: &str,
) -> Result<DeliverableReference, Error<P>> {
    let index = first_matching_reference(references.len(), |index| {
        references[index].id().is_ok_and(|id| id == delivery)
    })
    .ok_or(DeliverableError::NotFound)?;
    Ok(references.swap_remove(index))
}

// formal: blocked — Layer 2 reader errors expose file and resource-access failure variants. Documents maps the observed variant to the public status.
fn status<P: DeliverablePorts>(result: Result<DeliverableStatus, Error<P>>) -> DeliverableStatus {
    use ObservedDeliverableFailure::*;
    deliverable_read_status(result.map_err(|error| match error {
        DeliverableError::Changed => ContentChanged,
        DeliverableError::File(error) => P::file_failure(&error),
        DeliverableError::Document(DocumentError::NotFound) => DocumentMissing,
        DeliverableError::Artifact(error) if P::artifact_refused(&error) => ArtifactAccessRefused,
        _ => Other,
    }))
}

type Context<P> = <<P as DeliverablePorts>::Artifacts as ArtifactAccess>::Context;
type Error<P> = DeliverableError<
    <<P as DeliverablePorts>::Reads as DeliverableAnswerReads<Context<P>>>::Error,
    <<P as DeliverablePorts>::Artifacts as ArtifactAccess>::Error,
    <<P as DeliverablePorts>::Files as DeliverableFiles<Context<P>>>::Error,
>;

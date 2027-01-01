use crate::{deliverable_reference as types, media};
mod ports;
mod runtime;
pub mod status;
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
use crate::document_artifacts::DocumentService;

use crate::deliverable_integrity::{
    deliverable_bytes_agree, deliverable_media_agrees, deliverable_metadata_agrees,
    DeliverableIdentity,
};
use crate::deliverable_lookup::first_encoded_reference;
use crate::deliverable_read_target::{
    deliverable_file_read_limit, deliverable_revision_cursor, deliverable_revision_index,
};
use crate::deliverable_status::deliverable_revision_status;
use cma_types::AgentId;
use status::{
    deliverable_file_target, deliverable_read_port, deliverable_service_status,
    retained_file_read_changed,
};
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
    // formal: no decision — Construct the service from the supplied ports.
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

    // formal: no decision — Replace the document port and retain the other port handles.
    pub fn with_documents(self: &Arc<Self>, documents: Arc<DocumentService>) -> Arc<Self> {
        Arc::new(Self {
            reads: self.reads.clone(),
            artifacts: self.artifacts.clone(),
            documents: Some(documents),
            files: self.files.clone(),
            task_store: self.task_store.clone(),
        })
    }

    // formal: no decision — Replace the file port and retain the other port handles.
    pub fn with_files(self: &Arc<Self>, files: Arc<P::Files>) -> Arc<Self> {
        Arc::new(Self {
            reads: self.reads.clone(),
            artifacts: self.artifacts.clone(),
            documents: self.documents.clone(),
            files: Some(files),
            task_store: self.task_store.clone(),
        })
    }

    // formal: no decision — Replace the task port and retain the other port handles.
    pub fn with_task_store(self: &Arc<Self>, store: Arc<P::Tasks>) -> Arc<Self> {
        Arc::new(Self {
            reads: self.reads.clone(),
            artifacts: self.artifacts.clone(),
            documents: self.documents.clone(),
            files: self.files.clone(),
            task_store: Some(store),
        })
    }

    // formal: core — Require the original Agent and selected resource, then apply the revision and receipt checks before emitting the marker. | deliverable_read_target::deliverable_revision_index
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
                let documents = deliverable_read_port(self.documents.as_ref())?;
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

    // formal: core — Classify the observed status for each retained reference in answer order and recheck the same answer before returning. | answer_deliverables::status::deliverable_service_status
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
            let observation = self.metadata(access, agent, &reference).await;
            let status = deliverable_service_status(&observation, P::file_failure, P::artifact_refused);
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

    // formal: no decision — Forward the fixed verified read and project its item, preserving errors.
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

    // formal: blocked — The final-answer and artifact/file ports are awaited. first_encoded_reference selects the earliest matching encoded delivery ID before reading bytes. | answer_deliverable_service_boundary::answer_deliverable_service_binds_downloads_and_task_writes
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

    // formal: core — Apply the port, revision and metadata rules to the supplied reference. | deliverable_integrity::deliverable_metadata_agrees
    async fn metadata(
        &self,
        access: &DeliverableAccess<'_, Context<P>>,
        agent: &AgentId,
        reference: &DeliverableReference,
    ) -> Result<DeliverableStatus, Error<P>> {
        let (name, media_type, size_bytes, sha256, status) = match &reference.resource {
            DeliverableResource::LiveFile { path } => {
                deliverable_read_port(self.files.as_ref())?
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
                let documents = deliverable_read_port(self.documents.as_ref())?;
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

    // formal: blocked — The final-answer and artifact/file ports are awaited. first_encoded_reference selects the first matching reference before the verified content read. | answer_deliverable_service_boundary::answer_deliverable_service_binds_downloads_and_task_writes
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

    // formal: core — Pass the admitted answer text and the requested Agent to the reference parser. | deliverable_reference_rules::marker_fence_line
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

    // formal: blocked — Async file, artifact and document readers supply the bytes. retained_file_read_changed maps file refusal; deliverable_bytes_agree binds the retained length and lazy SHA-256 before deliverable_media_agrees. | answer_deliverable_service_boundary::answer_deliverable_service_binds_downloads_and_task_writes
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
                    .map_err(|error| {
                        if retained_file_read_changed(&error, P::file_failure) {
                            DeliverableError::Changed
                        } else {
                            error
                        }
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
                let documents = deliverable_read_port(self.documents.as_ref())?;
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
        if !deliverable_bytes_agree(
            reference.size_bytes,
            &reference.sha256,
            &bytes,
            crate::document_artifacts::digest,
        ) {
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

    // formal: core — Require the configured file port and the exact requested path before reading receipt contents. | answer_deliverables::status::deliverable_file_target
    async fn file(
        &self,
        access: &DeliverableAccess<'_, Context<P>>,
        agent: &AgentId,
        path: &str,
        max_bytes: u64,
    ) -> Result<(u64, String, Vec<u8>), Error<P>> {
        let files = deliverable_read_port(self.files.as_ref())?;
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
        deliverable_file_target(path, actual_path)?;
        let bytes = files.content(&receipt).map_err(DeliverableError::File)?;
        Ok((size_bytes, sha256.into(), bytes))
    }
}

// formal: blocked — DeliverableReference::id serializes and hashes each reference. first_encoded_reference selects the first matching index. | answer_deliverable_service_boundary::answer_deliverable_service_binds_downloads_and_task_writes
fn lookup_reference<P: DeliverablePorts>(
    mut references: Vec<DeliverableReference>,
    delivery: &str,
) -> Result<DeliverableReference, Error<P>> {
    let index = first_encoded_reference(references.len(), delivery, |index| {
        references[index].id().ok()
    })
    .ok_or(DeliverableError::NotFound)?;
    Ok(references.swap_remove(index))
}

// formal: core — Apply the file and artifact classifications to the actual service variant. | answer_deliverables::status::deliverable_service_status
fn status<P: DeliverablePorts>(result: Result<DeliverableStatus, Error<P>>) -> DeliverableStatus {
    deliverable_service_status(&result, P::file_failure, P::artifact_refused)
}

type Context<P> = <<P as DeliverablePorts>::Artifacts as ArtifactAccess>::Context;
type Error<P> = DeliverableError<
    <<P as DeliverablePorts>::Reads as DeliverableAnswerReads<Context<P>>>::Error,
    <<P as DeliverablePorts>::Artifacts as ArtifactAccess>::Error,
    <<P as DeliverablePorts>::Files as DeliverableFiles<Context<P>>>::Error,
>;

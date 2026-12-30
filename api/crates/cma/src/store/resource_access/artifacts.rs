use crate::store::transaction_terminal::GuardedTerminal as _;
use cma_access::artifact_store::{artifact_metadata_projection, artifact_page_query};
use cma_documents::agent_artifact_admission::has_artifact_capacity;
use cma_documents::agent_artifact_envelope::{
    validate_artifact_envelope, ArtifactEnvelopeAgreement,
};
use cma_documents::agent_artifact_transaction::{
    finish_artifact_publication, retry_artifact_publication_body,
};
use cma_documents::mongo_store::commit_state;
use cma_documents::rules::authority_replaced;
use futures_util::TryStreamExt;
use layer2_core::resource_access::{ResourceAccessError, ResourceAccessStoreError};
use layer2_core::sandbox::agent_artifacts::*;
use mongodb::{
    bson::{doc, Document},
    ClientSession, Collection, IndexModel,
};

use super::super::sandbox_mongo::{
    commit_transaction, is_duplicate_key, is_transient, read_record, record_bson,
    start_transaction, MongoSandboxStore, DOCUMENT_SCHEMA_VERSION, TRANSACTION_ATTEMPTS,
};
use super::{fence_lineage, snapshot};

enum ArtifactStoreFailure {
    Access(ResourceAccessError),
    Driver(mongodb::error::Error),
}
impl From<ResourceAccessError> for ArtifactStoreFailure {
    fn from(value: ResourceAccessError) -> Self {
        Self::Access(value)
    }
}
impl From<ResourceAccessStoreError> for ArtifactStoreFailure {
    fn from(value: ResourceAccessStoreError) -> Self {
        Self::Access(value.into())
    }
}
impl From<mongodb::error::Error> for ArtifactStoreFailure {
    fn from(value: mongodb::error::Error) -> Self {
        Self::Driver(value)
    }
}
impl From<super::ReadError> for ArtifactStoreFailure {
    fn from(value: super::ReadError) -> Self {
        match value {
            super::ReadError::Domain(value) => value.into(),
            super::ReadError::Driver(value) => value.into(),
        }
    }
}

#[async_trait::async_trait]
impl AgentArtifactStore<layer2_core::resource_access::ResourceAccessService> for MongoSandboxStore {
    async fn agent_artifact_metadata(
        &self,
        binding: &ArtifactBinding,
        id: &str,
    ) -> Result<Option<StoredAgentArtifactMetadata>, ResourceAccessStoreError> {
        let mut filter = binding_filter(binding)?;
        filter.insert("_id", id);
        let stored = self
            .agent_artifacts
            .find_one(filter)
            .projection(artifact_metadata_projection())
            .await
            .map_err(|_| ResourceAccessStoreError::Unavailable)?;
        stored.as_ref().map(read_metadata).transpose()
    }

    // formal: blocked — Mongo Client::start_session, guarded abort and guarded commit are awaited. Documents decides body retry and the terminal action from the driver observations.
    async fn publish_artifact(
        &self,
        request: &ArtifactPublication,
    ) -> Result<StoredAgentArtifact, ResourceAccessError> {
        for _ in 0..TRANSACTION_ATTEMPTS {
            request.require_current()?;
            let mut session = self
                .client
                .start_session()
                .await
                .map_err(|_| ResourceAccessStoreError::Unavailable)?;
            start_transaction(&mut session)
                .await
                .map_err(|_| ResourceAccessStoreError::Unavailable)?;
            let record = match publish(self, request, &mut session).await {
                Ok(record) => record,
                Err(error) => {
                    let _ = session.abort_guarded().await;
                    match error {
                        ArtifactStoreFailure::Access(error) => return Err(error),
                        ArtifactStoreFailure::Driver(error) => {
                            let transient = is_transient(&error);
                            let duplicate = !transient && is_duplicate_key(&error);
                            if retry_artifact_publication_body(transient, duplicate) {
                                continue;
                            }
                            return Err(ResourceAccessStoreError::Unavailable.into());
                        }
                    }
                }
            };
            if let Err(error) = request.require_current() {
                let _ = session.abort_guarded().await;
                return Err(error);
            }
            let outcome = commit_state(commit_transaction(&mut session).await);
            if let Some(record) = finish_artifact_publication(outcome, record)
                .map_err(|_| ResourceAccessStoreError::Unavailable)?
            {
                return Ok(record);
            }
        }
        Err(ResourceAccessStoreError::Conflict.into())
    }
    // formal: blocked — Mongo find, metadata projection, sort and cursor collection are driver calls. Documents supplies the validated exclusive cursor and exact lookahead bound.
    async fn agent_artifacts(
        &self,
        binding: &ArtifactBinding,
        page: &ArtifactPageRequest,
    ) -> Result<Vec<StoredAgentArtifactMetadata>, ResourceAccessStoreError> {
        page.validate()?;
        let query =
            artifact_page_query(binding_filter(binding)?, page.cursor.as_deref(), page.limit);
        let documents: Vec<Document> = self
            .agent_artifacts
            .find(query.filter)
            .projection(query.projection)
            .sort(query.sort)
            .limit(query.limit)
            .await
            .map_err(|_| ResourceAccessStoreError::Unavailable)?
            .try_collect()
            .await
            .map_err(|_| ResourceAccessStoreError::Unavailable)?;
        documents.iter().map(read_metadata).collect()
    }
    async fn agent_artifact(
        &self,
        binding: &ArtifactBinding,
        id: &str,
    ) -> Result<Option<StoredAgentArtifact>, ResourceAccessStoreError> {
        let mut filter = binding_filter(binding)?;
        filter.insert("_id", id);
        self.agent_artifacts
            .find_one(filter)
            .await
            .map_err(|_| ResourceAccessStoreError::Unavailable)?
            .as_ref()
            .map(read)
            .transpose()
    }
}

// formal: blocked — Mongo find_one, count_documents, update_one and insert_one are awaited. Documents checks replay, capacity and the exact matched count before insertion.
async fn publish(
    store: &MongoSandboxStore,
    request: &ArtifactPublication,
    session: &mut ClientSession,
) -> Result<StoredAgentArtifact, ArtifactStoreFailure> {
    let snapshot = snapshot::read(store, &request.target(), session).await?;
    request.validate_snapshot(&snapshot)?;
    if let Some(previous) = store
        .agent_artifacts
        .find_one(doc! {"_id":&request.record().metadata.id})
        .session(&mut *session)
        .await?
    {
        return Ok(request.replay(read(&previous)?)?);
    }
    let count = store
        .agent_artifacts
        .count_documents(doc! {"agent_id":request.record().metadata.agent_id.as_str()})
        .session(&mut *session)
        .await?;
    if !has_artifact_capacity(count) {
        return Err(ResourceAccessStoreError::Capacity.into());
    }
    // Every share mutation and ancestry write conflicts with this guard; even
    // first publication under a legacy personal root cannot race a policy edit.
    fence_lineage(store, &snapshot, session).await?;
    let changed = store.agents.update_one(
        doc! {"_id": request.record().metadata.agent_id.as_str(), "channel_history_seal": {"$exists": false}},
        doc! {"$inc": {"artifact_history_fence": 1_i64}},
    ).session(&mut *session).await?;
    authority_replaced(changed.matched_count).map_err(|_| ResourceAccessStoreError::Conflict)?;
    request.require_current()?;
    store
        .agent_artifacts
        .insert_one(document(request.record())?)
        .session(&mut *session)
        .await?;
    Ok(request.record().clone())
}

fn read_metadata(
    stored: &Document,
) -> Result<StoredAgentArtifactMetadata, ResourceAccessStoreError> {
    let record: StoredAgentArtifactMetadata =
        read_record(stored).map_err(|_| ResourceAccessStoreError::Corrupt)?;
    record.validate()?;
    let expected = indexed_fields(&record.binding, &record.metadata.id)?;
    validate_indexed_envelope(stored, &expected)?;
    Ok(record)
}

fn binding_filter(binding: &ArtifactBinding) -> Result<Document, ResourceAccessStoreError> {
    Ok(doc! {"agent_id":binding.agent_id.as_str(),
    "binding":record_bson(binding).map_err(|_| ResourceAccessStoreError::Corrupt)?})
}
fn indexed_fields(
    binding: &ArtifactBinding,
    artifact_id: &str,
) -> Result<Document, ResourceAccessStoreError> {
    let mut fields = binding_filter(binding)?;
    fields.insert("_id", artifact_id);
    fields.insert("document_schema_version", DOCUMENT_SCHEMA_VERSION);
    Ok(fields)
}

// formal: blocked — BSON Document::get and Bson equality supply the four field observations. Documents decides whether the indexed envelope agrees.
fn validate_indexed_envelope(
    stored: &Document,
    expected: &Document,
) -> Result<(), ResourceAccessStoreError> {
    let agrees = |field: &str| {
        expected
            .get(field)
            .is_some_and(|value| stored.get(field) == Some(value))
    };
    validate_artifact_envelope(ArtifactEnvelopeAgreement {
        artifact_id: agrees("_id"),
        agent_id: agrees("agent_id"),
        binding: agrees("binding"),
        schema_version: agrees("document_schema_version"),
    })
    .map_err(|_| ResourceAccessStoreError::Corrupt)
}

fn document(record: &StoredAgentArtifact) -> Result<Document, ResourceAccessStoreError> {
    record.content()?;
    let mut document = indexed_fields(&record.binding, &record.metadata.id)?;
    document.insert(
        "record",
        record_bson(record).map_err(|_| ResourceAccessStoreError::Corrupt)?,
    );
    Ok(document)
}
fn read(stored: &Document) -> Result<StoredAgentArtifact, ResourceAccessStoreError> {
    let record = read_record(stored).map_err(|_| ResourceAccessStoreError::Corrupt)?;
    let expected = document(&record)?;
    validate_indexed_envelope(stored, &expected)?;
    Ok(record)
}

pub(in crate::store) async fn ensure_artifact_indexes(
    collection: &Collection<Document>,
) -> Result<(), layer2_core::StoreError> {
    crate::store::schema::startup_indexes(
        collection,
        [IndexModel::builder()
            .keys(doc! {"agent_id":1,"_id":1})
            .build()],
    )
    .await
    .map_err(|_| layer2_core::StoreError::Unavailable("create Agent artifact index".into()))?;
    Ok(())
}

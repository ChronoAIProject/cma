//! Read erasure fences before committing newly usable draft/default/fork pins.
use cma_kit_mongo::transactions::{is_duplicate_key, CommitResolution};
use mongodb::{
    bson::{doc, Document},
    error::{Error as MongoError, ErrorKind, WriteFailure, UNKNOWN_TRANSACTION_COMMIT_RESULT},
    ClientSession, Collection, Database,
};

use crate::{
    activity_storage::mongo::{ActivityDoc, ACTIVITY},
    rules::{draft_transaction_conflict, settings_fence_matched},
};

use super::ProfileStoreError;

#[derive(Debug)]
pub enum Error {
    ReferenceUnavailable,
    Driver(mongodb::error::Error),
}

pub enum Mutation {
    Insert {
        collection: Collection<Document>,
        document: Document,
    },
    Update {
        collection: Collection<Document>,
        filter: Document,
        update: Document,
    },
    Replace {
        collection: Collection<Document>,
        filter: Document,
        document: Document,
    },
    Settings {
        collection: Collection<Document>,
        filter: Document,
        pipeline: Vec<Document>,
        upsert: bool,
        audit: Option<Box<ActivityDoc>>,
    },
}

impl Mutation {
    // formal: no decision — Borrow the collection from the supplied mutation variant.
    fn collection(&self) -> &Collection<Document> {
        match self {
            Self::Insert { collection, .. }
            | Self::Update { collection, .. }
            | Self::Replace { collection, .. }
            | Self::Settings { collection, .. } => collection,
        }
    }

    // formal: no decision — Issue the fixed read-only successor command against the existing collection.
    pub async fn establish_read_only_successor(&self, session: &mut ClientSession) {
        let _ = self
            .collection()
            .find_one(doc! {"_id":{"$in":[]}})
            .projection(doc! {"_id":1_i32})
            .session(session)
            .await;
    }

    // formal: blocked — The MongoDB driver supplies the mutation result and its optional after-image. | rules::settings_fence_matched
    pub async fn apply(
        &self,
        db: &Database,
        session: &mut mongodb::ClientSession,
    ) -> mongodb::error::Result<Option<Document>> {
        match self {
            Self::Insert {
                collection,
                document,
            } => {
                collection
                    .insert_one(document.clone())
                    .session(session)
                    .await?;
                Ok(Some(document.clone()))
            }
            Self::Update {
                collection,
                filter,
                update,
            } => {
                let result = collection
                    .update_one(filter.clone(), update.clone())
                    .session(session)
                    .await?;
                Ok(settings_fence_matched(result.matched_count).then_some(doc! {}))
            }
            Self::Replace {
                collection,
                filter,
                document,
            } => {
                let result = collection
                    .replace_one(filter.clone(), document.clone())
                    .session(session)
                    .await?;
                Ok(settings_fence_matched(result.matched_count).then(|| document.clone()))
            }
            Self::Settings {
                collection,
                filter,
                pipeline,
                upsert,
                audit,
            } => {
                let updated = collection
                    .find_one_and_update(filter.clone(), pipeline.clone())
                    .return_document(mongodb::options::ReturnDocument::After)
                    .upsert(*upsert)
                    .session(&mut *session)
                    .await?;
                if let (Some(_), Some(entry)) = (&updated, audit.as_deref()) {
                    db.collection::<ActivityDoc>(ACTIVITY)
                        .insert_one(entry)
                        .session(session)
                        .await
                        .map_err(|_| {
                            mongodb::error::Error::custom("platform Configure audit insert failed")
                        })?;
                }
                Ok(updated)
            }
        }
    }
}

/// Application authority and guarded MongoDB transaction terminals for one attempt.
#[async_trait::async_trait]
pub trait DraftAdmissionPort: Send {
    async fn start(&mut self) -> mongodb::error::Result<()>;
    async fn read_pins(&mut self) -> mongodb::error::Result<bool>;
    async fn apply(&mut self) -> mongodb::error::Result<Option<Document>>;
    async fn abort(&mut self);
    async fn commit(&mut self) -> CommitResolution<MongoError>;
    async fn retire_failed_commit(&mut self);
}

/// Run one attempt. An unsuccessful admission or missing after-image cannot reach commit.
// formal: blocked — Awaited transaction and MongoDB replies supply the admission, after-image and terminal outcomes. | rules::draft_pin_admission_gate
pub async fn transact_in(port: &mut impl DraftAdmissionPort) -> Result<Option<Document>, Error> {
    port.start().await.map_err(Error::Driver)?;
    if let Err(refusal) = crate::rules::draft_pin_admission_gate(port.read_pins().await) {
        port.abort().await;
        return Err(refusal.map_or(Error::ReferenceUnavailable, Error::Driver));
    }
    let result = match port.apply().await {
        Ok(Some(value)) => value,
        absent_or_error => {
            port.abort().await;
            return absent_or_error.map_err(Error::Driver);
        }
    };
    match port.commit().await {
        CommitResolution::Committed => Ok(Some(result)),
        CommitResolution::Retry(error)
        | CommitResolution::Unknown(error)
        | CommitResolution::Failed(error) => {
            port.retire_failed_commit().await;
            Err(Error::Driver(error))
        }
    }
}

// formal: blocked — The MongoDB driver provides the command type, code and commit label. | rules::draft_transaction_conflict, cma_kit_mongo::transactions::rules::duplicate_key
pub fn profile_error(error: Error) -> ProfileStoreError {
    match error {
        Error::ReferenceUnavailable => ProfileStoreError::ReferenceUnavailable,
        Error::Driver(error) if is_duplicate_key(&error) => ProfileStoreError::Duplicate,
        Error::Driver(error) if is_transaction_conflict(&error) => ProfileStoreError::Conflict,
        Error::Driver(error) => ProfileStoreError::Unavailable(error.to_string()),
    }
}

// formal: blocked — The MongoDB driver supplies the outer error kind, code and unknown commit label. | rules::draft_transaction_conflict
pub fn is_transaction_conflict(error: &MongoError) -> bool {
    let code = match error.kind.as_ref() {
        ErrorKind::Command(command) => Some(command.code),
        ErrorKind::Write(WriteFailure::WriteError(write)) => Some(write.code),
        _ => None,
    };
    draft_transaction_conflict(
        error.contains_label(UNKNOWN_TRANSACTION_COMMIT_RESULT),
        code,
    )
}

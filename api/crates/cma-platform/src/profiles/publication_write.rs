//! Conditional advancement of a profile's publication revision.

use async_trait::async_trait;
use mongodb::{
    bson::{doc, Bson, Document},
    options::ReturnDocument,
    ClientSession, Collection,
};

use cma_kit_mongo::{signed, unsigned};

use crate::rules::{
    profile_publication_initial_guard, profile_publication_miss, profile_publication_revision,
};

use super::store::ProfileStoreError;

#[derive(Debug)]
pub enum PublishError {
    Domain(ProfileStoreError),
    Driver(mongodb::error::Error),
}

pub struct PublicationSchema {
    pub version: i64,
    pub require_version: fn(&Document) -> Result<(), String>,
}

#[async_trait]
pub trait PublicationWritePort {
    async fn update(
        &mut self,
        filter: Document,
        update: Document,
    ) -> mongodb::error::Result<Option<Document>>;
    async fn exists(&mut self, id: &str) -> mongodb::error::Result<bool>;
}

struct MongoPublicationWrite<'a> {
    collection: &'a Collection<Document>,
    session: &'a mut ClientSession,
}

#[async_trait]
impl PublicationWritePort for MongoPublicationWrite<'_> {
    // formal: no decision — Forward the exact update to MongoDB and request its after-image in the caller's session.
    async fn update(
        &mut self,
        filter: Document,
        update: Document,
    ) -> mongodb::error::Result<Option<Document>> {
        self.collection
            .find_one_and_update(filter, update)
            .return_document(ReturnDocument::After)
            .session(&mut *self.session)
            .await
    }

    // formal: no decision — Read the row by its exact identifier in the caller's session and forward its presence.
    async fn exists(&mut self, id: &str) -> mongodb::error::Result<bool> {
        self.collection
            .find_one(doc! { "_id": id })
            .projection(doc! { "document_schema_version": 1 })
            .session(&mut *self.session)
            .await
            .map(|row| row.is_some())
    }
}

// formal: core — Use the caller's MongoDB collection and session for the verified publication decision. | rules::profile_publication_initial_guard
pub async fn advance_publication(
    collection: &Collection<Document>,
    session: &mut ClientSession,
    schema: PublicationSchema,
    id: &str,
    expected: u64,
    published_at: &str,
    initial_only: bool,
) -> Result<(Document, u32), PublishError> {
    execute_publication_write(
        &mut MongoPublicationWrite {
            collection,
            session,
        },
        schema,
        id,
        expected,
        published_at,
        initial_only,
    )
    .await
}

// formal: core — Apply the verified initial guard, update-miss disposition and revision bound through the caller's write port and schema codec. | rules::profile_publication_initial_guard
pub async fn execute_publication_write(
    port: &mut impl PublicationWritePort,
    schema: PublicationSchema,
    id: &str,
    expected: u64,
    published_at: &str,
    initial_only: bool,
) -> Result<(Document, u32), PublishError> {
    let mut filter = doc! {
        "_id": id,
        "document_schema_version": schema.version,
        "draft_version": signed(expected, "expected profile draft version")
            .map_err(ProfileStoreError::Corrupt)
            .map_err(PublishError::Domain)?,
        "retired_at": Bson::Null,
        "account_erasure_fenced": { "$ne": true },
    };
    // Ordinary publication can reuse a draft version. Initial creation
    // must consume the unpublished state in the same write.
    if let Some(previous_revision) = profile_publication_initial_guard(initial_only) {
        filter.insert("last_revision", previous_revision);
    }
    let profile = port
        .update(
            filter,
            doc! {
                "$inc": { "last_revision": 1_i64 },
                "$set": { "latest_published_at": published_at },
            },
        )
        .await
        .map_err(PublishError::Driver)?;
    let Some(profile) = profile else {
        let exists = port.exists(id).await.map_err(PublishError::Driver)?;
        return Err(PublishError::Domain(profile_publication_miss(
            exists,
            ProfileStoreError::Conflict,
            ProfileStoreError::NotFound,
        )));
    };
    (schema.require_version)(&profile)
        .map_err(ProfileStoreError::Corrupt)
        .map_err(PublishError::Domain)?;
    let number = profile
        .get_i64("last_revision")
        .map_err(|error| ProfileStoreError::Corrupt(error.to_string()))
        .and_then(|value| unsigned(value, "profile revision").map_err(ProfileStoreError::Corrupt))
        .and_then(|value| profile_publication_revision(value).ok_or(ProfileStoreError::Conflict))
        .map_err(PublishError::Domain)?;
    Ok((profile, number))
}

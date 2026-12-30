//! Conditional advancement of a profile's publication revision.

use async_trait::async_trait;
use mongodb::{
    bson::{doc, Bson, Document},
    options::ReturnDocument,
    ClientSession, Collection,
};

use super::{signed, unsigned, ProfileStoreError};

#[derive(Debug)]
pub(in crate::store) enum PublishError {
    Domain(ProfileStoreError),
    Driver(mongodb::error::Error),
}

pub(in crate::store) struct PublicationSchema {
    pub version: i64,
    pub require_version: fn(&Document) -> Result<(), String>,
}

#[async_trait]
pub(in crate::store) trait PublicationWritePort {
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

    async fn exists(&mut self, id: &str) -> mongodb::error::Result<bool> {
        self.collection
            .find_one(doc! { "_id": id })
            .projection(doc! { "document_schema_version": 1 })
            .session(&mut *self.session)
            .await
            .map(|row| row.is_some())
    }
}

pub(in crate::store) async fn advance_publication(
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

pub(in crate::store) async fn execute_publication_write(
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
    if initial_only {
        // Ordinary publication can reuse a draft version. Initial creation
        // must consume the unpublished state in the same write.
        filter.insert("last_revision", 0_i64);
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
        return Err(PublishError::Domain(if exists {
            ProfileStoreError::Conflict
        } else {
            ProfileStoreError::NotFound
        }));
    };
    (schema.require_version)(&profile)
        .map_err(ProfileStoreError::Corrupt)
        .map_err(PublishError::Domain)?;
    let number = profile
        .get_i64("last_revision")
        .map_err(|error| ProfileStoreError::Corrupt(error.to_string()))
        .and_then(|value| unsigned(value, "profile revision").map_err(ProfileStoreError::Corrupt))
        .and_then(|value| u32::try_from(value).map_err(|_| ProfileStoreError::Conflict))
        .map_err(PublishError::Domain)?;
    Ok((profile, number))
}

#[cfg(test)]
#[path = "publication_write_tests.rs"]
mod publication_write_tests;

//! Transactional reads of protected exact-pin evidence for profile publication.

use crate::rules::record_workspace_publication_name;

use super::references::{
    reference_is_readable, verify_agent_revision, verify_workspace_revision, InheritedReferences,
};
use super::{
    AgentProfile, AgentProfileRevision, ProfileError, ProfileStoreError, SandboxProfile,
    SandboxProfileRevision, WorkspaceProfile, WorkspaceProfileRevision,
};
use mongodb::bson::{doc, Document};
use mongodb::{ClientSession, Collection, Database};

use super::publication_write::PublishError;

/// The active transaction supplies the pin fence and its typed decoders.
pub struct PublicationReferences<'a> {
    pub agent_profiles: &'a Collection<Document>,
    pub agent_revisions: &'a Collection<Document>,
    pub workspace_profiles: &'a Collection<Document>,
    pub workspace_revisions: &'a Collection<Document>,
    pub sandbox_revisions: &'a Collection<Document>,
    pub database: Database,
    pub read_agent: fn(&Document) -> Result<AgentProfile, ProfileStoreError>,
    pub read_agent_revision: fn(&Document) -> Result<AgentProfileRevision, ProfileStoreError>,
    pub read_workspace: fn(&Document) -> Result<WorkspaceProfile, ProfileStoreError>,
    pub read_workspace_revision:
        fn(&Document) -> Result<WorkspaceProfileRevision, ProfileStoreError>,
    pub read_sandbox_revision: fn(&Document) -> Result<SandboxProfileRevision, ProfileStoreError>,
}

/// Admission verifies lifecycle fences through the same MongoDB transaction.
#[async_trait::async_trait]
pub trait PublicationPins: Sync {
    async fn agent(
        &self,
        database: &Database,
        id: &str,
        revision: u32,
        digest: &str,
        session: &mut ClientSession,
    ) -> mongodb::error::Result<bool>;

    async fn workspace(
        &self,
        database: &Database,
        id: &str,
        revision: u32,
        digest: &str,
        session: &mut ClientSession,
    ) -> mongodb::error::Result<bool>;
}

// formal: core — Read immutable provenance, then check each exact child revision and its transactional fence. | rules::profile_reference_readable
pub async fn workspace_references(
    store: &PublicationReferences<'_>,
    pins: &impl PublicationPins,
    parent: &WorkspaceProfile,
    session: &mut ClientSession,
) -> Result<(), PublishError> {
    let mut inherited = InheritedReferences::default();
    if let Some(source) = &parent.forked_from {
        let document = find(
            store.workspace_revisions,
            doc! {
                "profile_id": source.id.as_str(), "revision": i64::from(source.revision),
            },
            session,
        )
        .await?;
        let revision = (store.read_workspace_revision)(&document).map_err(PublishError::Domain)?;
        inherited
            .inherit_workspace(parent, &revision)
            .map_err(PublishError::Domain)?;
    }
    let filter = doc! { "profile_id": parent.id.as_str() };
    let mut cursor = store
        .workspace_revisions
        .find(filter)
        .session(&mut *session)
        .await
        .map_err(PublishError::Driver)?;
    while let Some(document) = cursor.next(&mut *session).await {
        let revision = (store.read_workspace_revision)(&document.map_err(PublishError::Driver)?)
            .map_err(PublishError::Domain)?;
        inherited
            .inherit_workspace(parent, &revision)
            .map_err(PublishError::Domain)?;
    }
    for reference in &parent.draft.agent_profiles {
        let document = find(
            store.agent_profiles,
            doc! { "_id": reference.id.as_str() },
            session,
        )
        .await?;
        let child = (store.read_agent)(&document).map_err(PublishError::Domain)?;
        if !reference_is_readable(
            &parent.owner,
            &child.owner,
            child.visibility,
            child.retired_at.is_some(),
            inherited.contains_agent(reference),
        ) {
            return Err(PublishError::Domain(
                ProfileStoreError::ReferenceUnavailable,
            ));
        }
        let document = find(
            store.agent_revisions,
            doc! {
                "profile_id": reference.id.as_str(), "revision": i64::from(reference.revision),
            },
            session,
        )
        .await?;
        let revision = (store.read_agent_revision)(&document).map_err(PublishError::Domain)?;
        verify_agent_revision(reference, &revision).map_err(PublishError::Domain)?;
        if !pins
            .agent(
                &store.database,
                reference.id.as_str(),
                reference.revision,
                &revision.digest,
                session,
            )
            .await
            .map_err(PublishError::Driver)?
        {
            return Err(PublishError::Domain(
                ProfileStoreError::ReferenceUnavailable,
            ));
        }
    }
    Ok(())
}

// formal: blocked — MongoDB cursor and transaction pin reads supply the observations. | rules::profile_reference_readable, rules::record_workspace_publication_name
pub async fn sandbox_references(
    store: &PublicationReferences<'_>,
    pins: &impl PublicationPins,
    parent: &SandboxProfile,
    session: &mut ClientSession,
) -> Result<(), PublishError> {
    let mut inherited = InheritedReferences::default();
    if let Some(source) = &parent.forked_from {
        let document = find(
            store.sandbox_revisions,
            doc! {
                "profile_id": source.id.as_str(), "revision": i64::from(source.revision),
            },
            session,
        )
        .await?;
        let revision = (store.read_sandbox_revision)(&document).map_err(PublishError::Domain)?;
        inherited
            .inherit_sandbox(parent, &revision)
            .map_err(PublishError::Domain)?;
    }
    let filter = doc! { "profile_id": parent.id.as_str() };
    let mut cursor = store
        .sandbox_revisions
        .find(filter)
        .session(&mut *session)
        .await
        .map_err(PublishError::Driver)?;
    while let Some(document) = cursor.next(&mut *session).await {
        let revision = (store.read_sandbox_revision)(&document.map_err(PublishError::Driver)?)
            .map_err(PublishError::Domain)?;
        inherited
            .inherit_sandbox(parent, &revision)
            .map_err(PublishError::Domain)?;
    }
    let mut names = Vec::new();
    for reference in &parent.draft.workspace_profiles {
        let document = find(
            store.workspace_profiles,
            doc! { "_id": reference.id.as_str() },
            session,
        )
        .await?;
        let child = (store.read_workspace)(&document).map_err(PublishError::Domain)?;
        if !reference_is_readable(
            &parent.owner,
            &child.owner,
            child.visibility,
            child.retired_at.is_some(),
            inherited.contains_workspace(reference),
        ) {
            return Err(PublishError::Domain(
                ProfileStoreError::ReferenceUnavailable,
            ));
        }
        let document = find(
            store.workspace_revisions,
            doc! {
                "profile_id": reference.id.as_str(), "revision": i64::from(reference.revision),
            },
            session,
        )
        .await?;
        let revision = (store.read_workspace_revision)(&document).map_err(PublishError::Domain)?;
        verify_workspace_revision(reference, &revision).map_err(PublishError::Domain)?;
        if !pins
            .workspace(
                &store.database,
                reference.id.as_str(),
                reference.revision,
                &revision.digest,
                session,
            )
            .await
            .map_err(PublishError::Driver)?
        {
            return Err(PublishError::Domain(
                ProfileStoreError::ReferenceUnavailable,
            ));
        }
        if !record_workspace_publication_name(&mut names, revision.content.name) {
            return Err(PublishError::Domain(
                ProfileError::new("duplicate_workspace_name", "workspace_profiles").into(),
            ));
        }
    }
    Ok(())
}

// formal: no decision — Read the supplied session filter and translate a missing row into the reference error.
async fn find(
    collection: &Collection<Document>,
    filter: Document,
    session: &mut ClientSession,
) -> Result<Document, PublishError> {
    collection
        .find_one(filter)
        .session(session)
        .await
        .map_err(PublishError::Driver)?
        .ok_or(PublishError::Domain(
            ProfileStoreError::ReferenceUnavailable,
        ))
}

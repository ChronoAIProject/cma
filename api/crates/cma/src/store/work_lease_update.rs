//! Preserve the application publication guard and the original Work Schema versions.
use cma_core_store::work_lease_update::{self as lease_update, OwnRuntimeVersions};
use mongodb::{bson::Document, results::UpdateResult, ClientSession, Collection};

pub(super) use lease_update::{sandbox_matches, workspace_matches};

const OWN_RUNTIME_VERSIONS: OwnRuntimeVersions = OwnRuntimeVersions {
    migration: super::work_schema::RUNTIME_MIGRATION_VERSION,
    image_origin: super::work_schema::RUNTIME_IMAGE_ORIGIN_VERSION,
    managed_machine: super::work_schema::MANAGED_MACHINE_ORIGIN_VERSION,
};

pub(super) async fn with_fence(
    rows: &Collection<Document>,
    filter: Document,
    fields: Option<Document>,
    counter: &str,
    session: &mut ClientSession,
) -> Result<UpdateResult, mongodb::error::Error> {
    lease_update::with_fence(
        rows,
        filter,
        fields,
        counter,
        session,
        OWN_RUNTIME_VERSIONS,
        super::work_publication::for_collection,
    )
    .await
}

pub(super) fn replacement(fields: Document) -> Vec<Document> {
    lease_update::replacement(fields, OWN_RUNTIME_VERSIONS)
}

pub(super) fn acquisition(fields: Document) -> Vec<Document> {
    lease_update::acquisition(fields, OWN_RUNTIME_VERSIONS)
}

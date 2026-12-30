//! Read Launch and handoff records in the caller's existing snapshot.

use layer2_core::ids::{LaunchId, ServiceHandoffId, SubjectId};
use layer2_core::trigger_domain::{Launch, LaunchStoreError, ServiceConnectionHandoff};
use mongodb::bson::{doc, Document};
use mongodb::options::ReadConcern;
use mongodb::{ClientSession, Collection};

use crate::launch_store_documents::{read_handoff, read_launch, StoredLaunch};
use crate::rules::owned_launch_snapshot;

// formal: blocked — mongodb::Collection reads the retained Launch aggregate. read_launch applies launch_mutation_version_positive and checks the stored projections. | launch_mutation_version_positive
pub async fn snapshot_launch(
    launches: &Collection<Document>,
    id: &LaunchId,
    session: &mut ClientSession,
) -> Result<Option<StoredLaunch>, LaunchStoreError> {
    find_snapshot(launches, doc! { "_id": id.as_str() }, session)
        .await?
        .as_ref()
        .map(read_launch)
        .transpose()
}

// formal: blocked — mongodb::Collection reads the specified owner and Launch. read_launch applies launch_mutation_version_positive and checks the stored projections. | launch_mutation_version_positive
pub async fn snapshot_owned_launch(
    launches: &Collection<Document>,
    id: &LaunchId,
    owner: &SubjectId,
    session: &mut ClientSession,
) -> Result<Option<Launch>, LaunchStoreError> {
    find_snapshot(
        launches,
        doc! { "_id": id.as_str(), "owner": owner.as_str() },
        session,
    )
    .await?
    .as_ref()
    .map(read_launch)
    .transpose()
    .map(|row| row.map(|stored| stored.launch))
}

// formal: core — Convert the proved exact ID and owner comparison to the retained corrupt refusal. | owned_launch_snapshot
pub fn require_owned_snapshot(
    id: &LaunchId,
    owner: &SubjectId,
    launch: &Launch,
) -> Result<(), LaunchStoreError> {
    if !owned_launch_snapshot(
        id.as_str(),
        owner.as_str(),
        launch.id.as_str(),
        launch.owner.as_str(),
    ) {
        return Err(LaunchStoreError::Corrupt(
            "owned Launch snapshot crossed its boundary".into(),
        ));
    }
    Ok(())
}

// formal: blocked — mongodb::Collection reads the retained handoff. read_handoff calls stored_text_field_matches for its query identity. | stored_text_field_matches
pub async fn snapshot_handoff(
    handoffs: &Collection<Document>,
    id: &ServiceHandoffId,
    session: &mut ClientSession,
) -> Result<Option<ServiceConnectionHandoff>, LaunchStoreError> {
    find_snapshot(handoffs, doc! { "_id": id.as_str() }, session)
        .await?
        .as_ref()
        .map(read_handoff)
        .transpose()
}

// formal: no decision — Read the supplied Mongo filter with snapshot concern in the caller's session.
async fn find_snapshot(
    collection: &Collection<Document>,
    selector: Document,
    session: &mut ClientSession,
) -> Result<Option<Document>, LaunchStoreError> {
    collection
        .find_one(selector)
        .read_concern(ReadConcern::snapshot())
        .session(session)
        .await
        .map_err(|error| LaunchStoreError::Unavailable(error.to_string()))
}

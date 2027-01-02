//! One point read on a session of the caller.

use mongodb::{bson::Document, ClientSession, Collection};

// formal: no decision — Read one row on this session, with snapshot read concern exactly when the caller asks for it.
pub async fn find_in_session(
    collection: &Collection<Document>,
    filter: Document,
    session: &mut ClientSession,
    snapshot: bool,
) -> mongodb::error::Result<Option<Document>> {
    cma_kit_mongo::snapshot_collection(collection, snapshot)
        .find_one(filter)
        .session(session)
        .await
}

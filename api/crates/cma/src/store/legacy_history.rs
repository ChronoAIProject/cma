use cma_core_store::CoreStore;
use mongodb::{bson::Document, ClientSession, Database};

pub(super) async fn tombstone(
    database: &Database,
    sandbox_id: &str,
    document: &Document,
    session: &mut ClientSession,
) -> Result<(), String> {
    CoreStore::new(database.clone())
        .retain_late_upload_tombstone(sandbox_id, document, session)
        .await
}

//! Independent retained revision evidence for missing admitted Trigger inputs.

use layer2_core::trigger_domain::{PublicTriggerId, TriggerId, TriggerStoreError};
use mongodb::bson::{doc, Document};
use mongodb::Collection;

use crate::trigger_definition_documents::{read_revision, revision_fenced};

pub async fn revision_proves_erasure(
    revisions: &Collection<Document>,
    id: &TriggerId,
    digest: &str,
    public_id: &PublicTriggerId,
) -> Result<bool, TriggerStoreError> {
    let row = revisions
        .find_one(doc! {"trigger_id":id.as_str(),"record.digest":digest})
        .sort(doc! {"revision":1_i32})
        .await
        .map_err(|error| {
            TriggerStoreError::Unavailable(format!("read publisher erasure evidence: {error}"))
        })?;
    if let Some(row) = row {
        let stored = read_revision(&row)?;
        if stored.trigger_id != id.as_str()
            || stored.revision.digest != digest
            || &stored.public_id != public_id
        {
            return Err(TriggerStoreError::Corrupt(
                "publisher erasure evidence crossed its Launch identity".into(),
            ));
        }
        if stored.revision.publisher_deleted || revision_fenced(&row)? {
            return Ok(true);
        }
    }
    Ok(false)
}

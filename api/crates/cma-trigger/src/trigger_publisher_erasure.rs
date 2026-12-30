//! Independent retained revision evidence for missing admitted Trigger inputs.

use layer2_core::trigger_domain::{PublicTriggerId, TriggerId, TriggerStoreError};
use mongodb::bson::{doc, Document};
use mongodb::Collection;

use crate::trigger_definition_document_rules::{
    publisher_revision_erasure, PublisherRevisionKey, RetainedPublisherRevision,
};
use crate::trigger_definition_documents::{read_revision, revision_fenced};

// formal: blocked — mongodb::Collection reads the retained revision. publisher_revision_erasure checks its exact identity and authority. | publisher_revision_erasure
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
    let observed = row.as_ref().map(read_evidence).transpose()?;
    publisher_revision_erasure(
        PublisherRevisionKey {
            trigger: id.as_str(),
            public: public_id.as_str(),
            digest,
        },
        observed
            .as_ref()
            .map(|(stored, fenced)| RetainedPublisherRevision {
                identity: PublisherRevisionKey {
                    trigger: &stored.trigger_id,
                    public: stored.public_id.as_str(),
                    digest: &stored.revision.digest,
                },
                publisher_deleted: stored.revision.publisher_deleted,
                erasure_fenced: *fenced,
            }),
    )
    .map_err(|_| {
        TriggerStoreError::Corrupt("publisher erasure evidence crossed its Launch identity".into())
    })
}

// formal: core — Decode the revision and require its proven BSON fence shape. | revision_fenced
fn read_evidence(
    row: &Document,
) -> Result<(crate::trigger_definition_documents::StoredRevision, bool), TriggerStoreError> {
    // Validate the complete immutable record before using its erasure evidence.
    let revision = read_revision(row)?;
    let fenced = revision_fenced(row)?;
    Ok((revision, fenced))
}

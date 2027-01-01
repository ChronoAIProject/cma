//! Project a document revision into an authenticated answer deliverable.

use super::{DocumentError, DocumentRuntimeAuthentication, DocumentService};
use crate::deliverable_reference::{DeliverableDescription, DeliverableReference};

// formal: core — DocumentService::deliverable_for_agent awaits live authority and obtains the exact requested revision through source_entry. The projection encodes the reference only after that read. | rules::source_entry
pub async fn deliverable_for_agent<A: DocumentRuntimeAuthentication + ?Sized>(
    service: &DocumentService,
    auth: &A,
    capability: &str,
    id: &str,
    revision: u64,
) -> Result<DeliverableDescription, DocumentError> {
    service
        .deliverable_for_agent(auth, capability, id, revision, |agent, metadata| {
            let reference = DeliverableReference::document(agent, id.into(), metadata);
            let marker = reference.marker().map_err(|_| DocumentError::Invalid)?;
            Ok(DeliverableDescription { reference, marker })
        })
        .await
}

//! Project a document revision into an authenticated answer deliverable.

use super::{DocumentError, DocumentRuntimeAuthentication, DocumentService};
use crate::deliverable_reference::{DeliverableDescription, DeliverableReference};

// formal: blocked — DocumentService::deliverable_for_agent awaits live document authority. The reference codec checks the marker before it can be published.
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

//! Every touched segmented child uses the same publication transaction.

use super::checkpoint_receipt::CheckpointBeginReads;
use super::integrity_write::materialize_logs;
use super::readback_rules::{
    first_match, first_publication, segmented_change, SegmentedChangeRoute,
};
use crate::agent_log_segments::{
    publication::{request_digest, result_digest, PublicationIdentity},
    read_format,
    writer_plan::AppendCapacity,
};
use crate::conversation_checkpoint_storage::{carry_fields, finish_published_text};
use crate::sandbox_transactions::ApplyError;
use crate::CoreStore;
use cma_kit_mongo::signed;
use futures_util::future::BoxFuture;
use layer2_core::sandbox::store::{SandboxLifecycleMutation, SandboxStoreError};
use layer2_core::sandbox::{Agent, AgentLogEntry};
use layer2_core::AgentId;
use mongodb::bson::{doc, Binary, Document};
use std::collections::BTreeMap;

/// One Agent change on a log that is already segmented.
pub struct SegmentedChange<'a> {
    pub operation: PublicationIdentity,
    pub current: &'a Agent,
    pub next: Agent,
    pub logs: Vec<AgentLogEntry>,
    pub capacity: AppendCapacity,
    pub result_digest: Binary,
    /// The captured Agent. The publication adds its source guards.
    pub filter: Document,
    /// Replacement and checkpoint fields. The publication owns the log head fields.
    pub fields: Document,
}

/// Publication of segmented logs on the caller's exclusive transaction.
pub trait SegmentedPublisher: CheckpointBeginReads {
    type Recorded;

    fn replacement_fields(&self, next: &Agent) -> Result<Document, SandboxStoreError>;

    fn publish<'a>(
        &'a mut self,
        change: SegmentedChange<'a>,
    ) -> BoxFuture<'a, Result<Self::Recorded, ApplyError>>;
}

impl CoreStore {
    /// Publish every changed Agent whose log is segmented and return its receipt.
    // formal: blocked — Read each changed Agent, publish the segmented ones in the order of the mutation and refuse an Agent named twice. | MongoDB driver, BSON, Agent aggregates and BTreeMap | Decided by lifecycle_transaction::readback_rules::first_match, lifecycle_transaction::readback_rules::segmented_change and lifecycle_transaction::readback_rules::first_publication. | unanswered_reads::only_a_known_stored_agent_can_be_published
    pub async fn publish_segmented_changes<P: SegmentedPublisher>(
        &self,
        publisher: &mut P,
        agents: &[Agent],
        mutation: &SandboxLifecycleMutation,
    ) -> Result<BTreeMap<AgentId, P::Recorded>, ApplyError> {
        let collection = self.agents();
        let mut receipts = BTreeMap::new();
        for change in &mutation.agents {
            let current = first_match(
                agents,
                &change.agent.id,
                |agent: &Agent, changed: &AgentId| agent.id == *changed,
            )
            .map(|index| &agents[index]);
            let row = match current {
                Some(current) => publisher
                    .read_row(&collection, current.id.as_str())
                    .await
                    .map_err(ApplyError::Driver)?,
                None => None,
            };
            let stored = match row {
                Some(row) => {
                    let segmented = read_format(&row).map_err(ApplyError::Domain)?.is_some();
                    Some((row, segmented))
                }
                None => None,
            };
            let (current, row) = match segmented_change(current, stored) {
                SegmentedChangeRoute::Publish(current, row) => (current, row),
                SegmentedChangeRoute::Complete => continue,
                SegmentedChangeRoute::Missing => {
                    return Err(ApplyError::Domain(SandboxStoreError::NotFound));
                }
            };
            let mut logs = materialize_logs(
                &current.id,
                current.conversation.last_seq,
                &change.logs,
                &mutation.appended_at,
            )
            .map_err(ApplyError::Domain)?;
            let mut next = change.agent.clone();
            finish_published_text(&row, current, &mut next, &mut logs)
                .map_err(ApplyError::Domain)?;
            let operation = PublicationIdentity {
                key: format!(
                    "lifecycle:{}:{}",
                    mutation.sandbox.revision, change.expected_revision
                ),
                fingerprint: request_digest(&(
                    &mutation.sandbox,
                    &change.agent,
                    &change.logs,
                    &mutation.events,
                    &mutation.appended_at,
                ))
                .map_err(ApplyError::Domain)?,
                appended_at: mutation.appended_at.clone(),
            };
            let mut fields = publisher
                .replacement_fields(&next)
                .map_err(ApplyError::Domain)?;
            carry_fields(&row, current, &next, &mut fields).map_err(ApplyError::Domain)?;
            let result_digest = result_digest(&next).map_err(ApplyError::Domain)?;
            let filter = doc! {
                "_id": current.id.as_str(),
                "sandbox_id": current.sandbox_id.as_str(),
                "owner": current.owner.as_str(),
                "revision": signed(change.expected_revision, "lifecycle revision")
                    .map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))?,
            };
            let recorded = publisher
                .publish(SegmentedChange {
                    operation,
                    current,
                    next,
                    logs,
                    capacity: AppendCapacity::StopOrFailure,
                    result_digest,
                    filter,
                    fields,
                })
                .await?;
            if !first_publication(receipts.insert(current.id.clone(), recorded)) {
                return Err(ApplyError::Domain(SandboxStoreError::Conflict));
            }
        }
        Ok(receipts)
    }
}

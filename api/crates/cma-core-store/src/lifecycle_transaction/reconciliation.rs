//! Exact original lifecycle effects in the original commit snapshot.

use super::checkpoint_receipt::{CheckpointChildRecords, CheckpointChildren};
use super::readback_rules::{
    commit_readback_time, first_match, next_receipt_effect, recorded_effect_confirmed,
    recorded_row_confirmed, ReceiptCounts, ReceiptEffect,
};
use crate::agent_log_codec::read_entry;
use crate::CoreStore;
use cma_kit_mongo::signed;
use futures_util::future::BoxFuture;
use layer2_core::sandbox::store::{sandbox_content_matches, SandboxStoreError};
use layer2_core::sandbox::{Agent, AgentLogEntry, Sandbox, SandboxEvent};
use mongodb::bson::{doc, Document, Timestamp};
use mongodb::options::ReadConcern;
use mongodb::{ClientSession, Collection};
use std::future::Future;

/// Everything that one lifecycle transaction wrote.
#[derive(Clone)]
pub struct LifecycleReceipt<Segment> {
    pub segmented: Vec<Segment>,
    pub sandbox: Sandbox,
    pub agents: Vec<Agent>,
    pub logs: Vec<AgentLogEntry>,
    pub events: Vec<SandboxEvent>,
    pub checkpoint_children: Option<CheckpointChildren>,
}

/// Readers of the rows that a lifecycle receipt names.
pub trait LifecycleReadback: Send + Sync {
    /// The receipt of one segmented Agent publication.
    type Segment: Send + Sync;

    fn checkpoint_children(&self) -> CheckpointChildRecords;

    fn read_sandbox(&self, row: &Document) -> Result<Sandbox, SandboxStoreError>;

    fn segment_agent<'a>(&self, segment: &'a Self::Segment) -> &'a Agent;

    /// Whether the snapshot holds exactly this segmented publication.
    fn segment_matches<'a>(
        &'a self,
        segment: &'a Self::Segment,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<bool, SandboxStoreError>>;

    /// Whether the snapshot holds exactly this event. Another event at its position is a conflict.
    fn event_matches<'a>(
        &'a self,
        event: &'a SandboxEvent,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<bool, SandboxStoreError>>;
}

impl CoreStore {
    /// Read an unknown commit back at its operation time. The caller bounds the wait.
    // formal: blocked — Without an operation time there is no snapshot to read. Otherwise report the commit only when the readback confirms every recorded effect. | MongoDB snapshot session and Timestamp | Decided by lifecycle_transaction::readback_rules::commit_readback_time and lifecycle_transaction::readback_rules::recorded_effect_confirmed. | unanswered_reads::an_unread_receipt_leaves_the_commit_unknown
    pub fn lifecycle_commit_reader<R>(
        &self,
        records: R,
        receipt: LifecycleReceipt<R::Segment>,
        operation_time: Option<Timestamp>,
        commit_error: &str,
    ) -> Result<
        impl Future<Output = Result<(), SandboxStoreError>> + Send + 'static,
        SandboxStoreError,
    >
    where
        R: LifecycleReadback + 'static,
        R::Segment: 'static,
    {
        let snapshot_time = commit_readback_time(operation_time).map_err(|_| {
            SandboxStoreError::Unavailable(format!(
                "sandbox lifecycle commit remained unknown without an operation time: {commit_error}"
            ))
        })?;
        let unresolved = commit_error.to_owned();
        let store = self.clone();
        Ok(async move {
            let mut session = store
                .database()
                .client()
                .start_session()
                .snapshot(true)
                .snapshot_time(snapshot_time)
                .await
                .map_err(unavailable)?;
            let matches = store
                .lifecycle_receipt_matches(&records, &receipt, &mut session)
                .await?;
            if recorded_effect_confirmed(Some(matches)) {
                Ok(())
            } else {
                Err(SandboxStoreError::Unavailable(format!(
                    "sandbox lifecycle commit remained unknown: {unresolved}"
                )))
            }
        })
    }

    /// Whether the caller's snapshot holds every effect of the receipt unchanged.
    // formal: blocked — Compare the Sandbox, its checkpoint children, segments, Agents, logs and events in this order and stop at the first difference. | MongoDB driver, BSON and lifecycle aggregates | Decided by lifecycle_transaction::readback_rules::next_receipt_effect, lifecycle_transaction::readback_rules::recorded_row_confirmed, lifecycle_transaction::readback_rules::first_match and lifecycle_transaction::readback_rules::recorded_effect_confirmed. | unanswered_reads::an_unread_receipt_leaves_the_commit_unknown
    pub async fn lifecycle_receipt_matches<R: LifecycleReadback>(
        &self,
        records: &R,
        receipt: &LifecycleReceipt<R::Segment>,
        session: &mut ClientSession,
    ) -> Result<bool, SandboxStoreError> {
        let children = records.checkpoint_children();
        let counts = ReceiptCounts {
            segments: receipt.segmented.len(),
            agents: receipt.agents.len(),
            logs: receipt.logs.len(),
            events: receipt.events.len(),
        };
        let mut effect = Some(ReceiptEffect::Sandbox);
        while let Some(current) = effect {
            let confirmed = match current {
                ReceiptEffect::Sandbox => {
                    let filter = doc! { "_id": receipt.sandbox.id.as_str() };
                    let actual = snapshot_row(&self.sandboxes(), filter, session)
                        .await?
                        .as_ref()
                        .map(|row| records.read_sandbox(row))
                        .transpose()?;
                    recorded_row_confirmed(
                        actual.as_ref(),
                        &receipt.sandbox,
                        |actual: &Sandbox, expected: &Sandbox| {
                            sandbox_content_matches(Some(actual), expected)
                        },
                    )
                }
                ReceiptEffect::Children => {
                    self.checkpoint_children_match(children, &receipt.checkpoint_children, session)
                        .await?
                }
                ReceiptEffect::Segment(index) => {
                    let recorded = &receipt.segmented[index];
                    // A segment of an Agent outside the receipt is not read at all.
                    let named = first_match(
                        &receipt.agents,
                        records.segment_agent(recorded),
                        |agent: &Agent, segment: &Agent| agent == segment,
                    );
                    let found = match named {
                        Some(_) => Some(records.segment_matches(recorded, session).await?),
                        None => None,
                    };
                    recorded_effect_confirmed(found)
                }
                ReceiptEffect::Agent(index) => {
                    let expected = &receipt.agents[index];
                    let filter = doc! { "_id": expected.id.as_str() };
                    let actual = snapshot_row(&self.agents(), filter, session)
                        .await?
                        .as_ref()
                        .map(children.agent)
                        .transpose()?;
                    recorded_row_confirmed(
                        actual.as_ref(),
                        expected,
                        |actual: &Agent, expected: &Agent| actual == expected,
                    )
                }
                ReceiptEffect::Log(index) => {
                    let expected = &receipt.logs[index];
                    let position = doc! {
                        "agent_id": expected.agent_id.as_str(),
                        "seq": signed(expected.seq, "reconciled lifecycle log sequence")
                            .map_err(SandboxStoreError::Corrupt)?,
                    };
                    let actual = snapshot_row(&self.agent_log_rows(), position, session)
                        .await?
                        .as_ref()
                        .map(read_entry)
                        .transpose()?;
                    recorded_row_confirmed(
                        actual.as_ref(),
                        expected,
                        |actual: &AgentLogEntry, expected: &AgentLogEntry| actual == expected,
                    )
                }
                ReceiptEffect::Event(index) => {
                    let found = records
                        .event_matches(&receipt.events[index], session)
                        .await?;
                    recorded_effect_confirmed(Some(found))
                }
            };
            if !confirmed {
                return Ok(false);
            }
            effect = next_receipt_effect(counts, current);
        }
        Ok(true)
    }
}

// formal: no decision — Read one row in the caller's snapshot.
async fn snapshot_row(
    collection: &Collection<Document>,
    filter: Document,
    session: &mut ClientSession,
) -> Result<Option<Document>, SandboxStoreError> {
    collection
        .find_one(filter)
        .read_concern(ReadConcern::snapshot())
        .session(session)
        .await
        .map_err(unavailable)
}

// formal: no decision — Construct the existing unavailable error.
fn unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

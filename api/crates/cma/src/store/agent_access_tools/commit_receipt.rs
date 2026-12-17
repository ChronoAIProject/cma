//! Exact durable Open/binding receipt resolution after an unknown commit result.
use std::future::Future;
use std::time::Duration;

use mongodb::bson::Timestamp;
use mongodb::options::ReadConcern;
use tokio::time::{timeout_at, Instant};

use super::execution::{bounded_retry_sleep, owner_is_stale, remaining_until};
use super::records::WrittenReceipt;
use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ReceiptMatch {
    MatchedTransitioned,
    MatchedUnchanged,
    Missing,
    Mismatched,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ReceiptResolution {
    Committed,
    Indeterminate,
    Refused,
    Erasing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ProbeOutcome {
    Resolved(ReceiptResolution),
    Missing,
    Mismatched,
    Transient,
}

pub(super) trait UnknownCommitProbe: Send {
    fn probe(&mut self, remaining: Duration) -> impl Future<Output = ProbeOutcome> + Send;
}

pub(super) fn classify_receipt_match(
    receipt: &WrittenReceipt,
    actual: Option<&OpenRecord>,
) -> ReceiptMatch {
    match actual {
        Some(record) if record == &receipt.expected => {
            if receipt.transitioned {
                ReceiptMatch::MatchedTransitioned
            } else {
                ReceiptMatch::MatchedUnchanged
            }
        }
        Some(_) => ReceiptMatch::Mismatched,
        None => ReceiptMatch::Missing,
    }
}

/// Read-only reconciliation within the original deadline after an unknown commit.
///
/// Missing or mismatched durable records leave the commit indeterminate and only
/// authorize bounded read-only re-probes within `deadline`, never a second write
/// or enrollment transaction.
pub(super) async fn reconcile_until_deadline<P: UnknownCommitProbe>(
    agent_id: &AgentId,
    deadline: Instant,
    probe: &mut P,
) -> ReceiptResolution {
    if remaining_until(deadline).is_none() {
        return ReceiptResolution::Indeterminate;
    }
    let jitter = uuid::Uuid::new_v4().as_u128() as u64;
    let mut attempt = 0usize;
    loop {
        if attempt > 0 {
            let Some(delay) = bounded_retry_sleep(attempt, jitter, Instant::now(), deadline) else {
                return ReceiptResolution::Indeterminate;
            };
            tokio::time::sleep(delay).await;
        }
        if owner_is_stale(Some(agent_id)) {
            return ReceiptResolution::Refused;
        }
        let Some(remaining) = remaining_until(deadline) else {
            return ReceiptResolution::Indeterminate;
        };
        match timeout_at(deadline, probe.probe(remaining)).await {
            Ok(ProbeOutcome::Resolved(resolution)) => return resolution,
            Ok(ProbeOutcome::Missing | ProbeOutcome::Mismatched | ProbeOutcome::Transient) => {
                attempt += 1;
            }
            Err(_) => return ReceiptResolution::Indeterminate,
        }
    }
}

struct MongoReceiptProbe<'a> {
    source: &'a MongoAgentAccessToolSource,
    receipt: &'a WrittenReceipt,
    read_session: &'a mut ClientSession,
    deadline: Instant,
}

impl UnknownCommitProbe for MongoReceiptProbe<'_> {
    async fn probe(&mut self, remaining: Duration) -> ProbeOutcome {
        let document = match self
            .source
            .store
            .agent_access_tools
            .find_one(doc! {"_id": &self.receipt.record_id})
            .read_concern(ReadConcern::majority())
            .max_time(remaining)
            .session(&mut *self.read_session)
            .await
        {
            Ok(document) => document,
            Err(error) if is_transient(&error) => return ProbeOutcome::Transient,
            Err(_) => return ProbeOutcome::Resolved(ReceiptResolution::Indeterminate),
        };
        let actual = match document {
            Some(document) => match self.source.records.read(&document) {
                Ok(record) => Some(record),
                Err(_) => return ProbeOutcome::Resolved(ReceiptResolution::Indeterminate),
            },
            None => None,
        };
        match classify_receipt_match(self.receipt, actual.as_ref()) {
            ReceiptMatch::MatchedTransitioned => {
                if owner_is_stale(Some(&self.receipt.expected.scope.creation.agent_id)) {
                    ProbeOutcome::Resolved(ReceiptResolution::Refused)
                } else {
                    ProbeOutcome::Resolved(ReceiptResolution::Committed)
                }
            }
            ReceiptMatch::MatchedUnchanged => ProbeOutcome::Resolved(
                self.source
                    .verify_unchanged_receipt_authority(
                        self.receipt,
                        self.read_session,
                        self.deadline,
                    )
                    .await,
            ),
            ReceiptMatch::Missing => ProbeOutcome::Missing,
            ReceiptMatch::Mismatched => ProbeOutcome::Mismatched,
        }
    }
}

impl MongoAgentAccessToolSource {
    pub(super) async fn resolve_unknown_commit(
        &self,
        receipt: &WrittenReceipt,
        operation_time: Option<Timestamp>,
        deadline: Instant,
    ) -> ReceiptResolution {
        if remaining_until(deadline).is_none() {
            return ReceiptResolution::Indeterminate;
        }
        let mut read_session = match timeout_at(
            deadline,
            self.store.client.start_session().causal_consistency(true),
        )
        .await
        {
            Ok(Ok(session)) => session,
            _ => return ReceiptResolution::Indeterminate,
        };
        if let Some(at) = operation_time {
            read_session.advance_operation_time(at);
        }
        let mut probe = MongoReceiptProbe {
            source: self,
            receipt,
            read_session: &mut read_session,
            deadline,
        };
        reconcile_until_deadline(
            &receipt.expected.scope.creation.agent_id,
            deadline,
            &mut probe,
        )
        .await
    }

    async fn verify_unchanged_receipt_authority(
        &self,
        receipt: &WrittenReceipt,
        read_session: &mut ClientSession,
        deadline: Instant,
    ) -> ReceiptResolution {
        let agent_id = &receipt.expected.scope.creation.agent_id;
        let snapshot = match timeout_at(
            deadline,
            super::super::agent_provenance::read_snapshot(&self.store, agent_id, read_session),
        )
        .await
        {
            Ok(Ok(snapshot)) => snapshot,
            Ok(Err(super::super::resource_access::ReadError::Domain(_))) => {
                return ReceiptResolution::Refused;
            }
            _ => return ReceiptResolution::Indeterminate,
        };
        let runtime = RuntimeHandle(receipt.expected.scope.runtime.runtime_id.clone());
        match validation::scope(&snapshot, &runtime) {
            Ok(scope) if scope == receipt.expected.scope => {}
            _ => return ReceiptResolution::Refused,
        }
        match timeout_at(
            deadline,
            self.require_owner_available(&snapshot.resource.lineage.sandbox.owner),
        )
        .await
        {
            Ok(Ok(())) => {}
            Ok(Err(Error::Erasing)) => return ReceiptResolution::Erasing,
            Ok(Err(Error::Refused)) => return ReceiptResolution::Refused,
            _ => return ReceiptResolution::Indeterminate,
        }
        match timeout_at(
            deadline,
            self.store
                .verify_agent_owner_in_session(agent_id, read_session),
        )
        .await
        {
            Ok(Ok(())) => ReceiptResolution::Committed,
            Ok(Err(super::super::agent_ownership::FenceError::Domain(_))) => {
                ReceiptResolution::Refused
            }
            _ => ReceiptResolution::Indeterminate,
        }
    }
}

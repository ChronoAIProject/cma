//! Exact durable Open/binding receipt resolution after an unknown commit result.
use mongodb::bson::Timestamp;
use mongodb::options::ReadConcern;
use tokio::time::{timeout_at, Instant};

use super::execution::{owner_is_stale, remaining_until};
use super::records::WrittenReceipt;
use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ReceiptMatch {
    MatchedTransitioned,
    MatchedUnchanged,
    Absent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ReceiptResolution {
    Committed,
    Absent,
    Refused,
    Erasing,
    Unresolved,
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
        _ => ReceiptMatch::Absent,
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
            return ReceiptResolution::Unresolved;
        }
        let mut read_session = match timeout_at(
            deadline,
            self.store.client.start_session().causal_consistency(true),
        )
        .await
        {
            Ok(Ok(session)) => session,
            _ => return ReceiptResolution::Unresolved,
        };
        if let Some(at) = operation_time {
            read_session.advance_operation_time(at);
        }
        let Some(remaining) = remaining_until(deadline) else {
            return ReceiptResolution::Unresolved;
        };
        let document = match timeout_at(
            deadline,
            self.store
                .agent_access_tools
                .find_one(doc! {"_id": &receipt.record_id})
                .read_concern(ReadConcern::majority())
                .max_time(remaining)
                .session(&mut read_session),
        )
        .await
        {
            Ok(Ok(document)) => document,
            _ => return ReceiptResolution::Unresolved,
        };
        let actual = match document {
            Some(document) => match self.records.read(&document) {
                Ok(record) => Some(record),
                Err(_) => return ReceiptResolution::Unresolved,
            },
            None => None,
        };
        match classify_receipt_match(receipt, actual.as_ref()) {
            ReceiptMatch::MatchedTransitioned => {
                if owner_is_stale(Some(&receipt.expected.scope.creation.agent_id)) {
                    ReceiptResolution::Refused
                } else {
                    ReceiptResolution::Committed
                }
            }
            ReceiptMatch::MatchedUnchanged => {
                self.verify_unchanged_receipt_authority(receipt, &mut read_session, deadline)
                    .await
            }
            ReceiptMatch::Absent => ReceiptResolution::Absent,
        }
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
            _ => return ReceiptResolution::Unresolved,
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
            _ => return ReceiptResolution::Unresolved,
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
            _ => ReceiptResolution::Unresolved,
        }
    }
}

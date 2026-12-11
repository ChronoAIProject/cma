//! A request that loses the insert for its scope answers with the operation
//! that won it, never with a second operation.

use super::admission::CREATE_ROUTE;
use super::*;
use crate::agent_lifecycle::payload_digest;
use layer2_core::operation_keys::DeterministicKeyTree;
use mongodb::{bson::Timestamp, ClientSession};

/// Bounds each wait for the winner: for its open transaction to end, and for
/// its insert to become majority-visible.
pub(super) const WINNER_READ_LIMIT: Duration = Duration::from_secs(5);

impl MongoAgentLifecycleStore {
    pub(super) async fn lookup_ingress(
        &self,
        owner: &SubjectId,
        key: &str,
        request: &AgentLifecycleCreateRequest,
    ) -> Result<Option<LifecycleRecord>, StoreError> {
        self.lookup_ingress_in(owner, key, request, None).await
    }

    /// Reads the operation that won this scope. `met_at` is the session time of
    /// the transaction that met it; the majority read waits, within a bound,
    /// for that time, so the loser returns the winner while its commit is still
    /// replicating. A read that does not wait may not see that commit yet.
    pub(super) async fn read_winner(
        &self,
        record: &LifecycleRecord,
        met_at: Option<Timestamp>,
    ) -> Result<CreateResult, LifecycleCreateError> {
        let mut session = self
            .operations
            .client()
            .start_session()
            .await
            .map_err(driver)?;
        if let Some(met_at) = met_at {
            session.advance_operation_time(met_at);
        }
        self.lookup_ingress_in(
            &SubjectId::new(&record.owner),
            &record.key,
            &record.input.request,
            Some(&mut session),
        )
        .await?
        .map(|existing| CreateResult::Existing(Box::new(existing)))
        .ok_or_else(|| {
            StoreError::Unavailable("lifecycle operation is not majority visible".into()).into()
        })
    }

    async fn lookup_ingress_in(
        &self,
        owner: &SubjectId,
        key: &str,
        request: &AgentLifecycleCreateRequest,
        session: Option<&mut ClientSession>,
    ) -> Result<Option<LifecycleRecord>, StoreError> {
        let scope = DeterministicKeyTree::ingress_scope_key(owner.as_str(), CREATE_ROUTE, key);
        let find = self.operations.find_one(doc! {
            "owner": owner.as_str(),
            "$or": [
                { "ingress_scope": scope },
                { "ingress_scope": { "$exists": false }, "key": key },
            ],
        });
        let record = match session {
            Some(session) => find.max_time(WINNER_READ_LIMIT).session(session).await,
            None => find.await,
        }
        .map_err(driver)?;
        if let Some(record) = &record {
            schema::require_current(record.document_schema_version)?;
            let saved = match &record.payload_sha256 {
                Some(digest) => digest.clone(),
                None => payload_digest(&record.input.request)?,
            };
            if saved != payload_digest(request)? {
                return Err(StoreError::RevisionConflict {
                    expected: 0,
                    actual: 1,
                });
            }
        }
        Ok(record)
    }
}

#[cfg(test)]
#[path = "winner_tests.rs"]
mod tests;

//! Serialize variable-window claims by Sandbox and retain exact correction receipts.
use super::*;
use crate::measured_ledger_rules::{
    measured_ledger_body_action, measured_ledger_commit_action, measured_ledger_interval_bounds,
    measured_ledger_interval_claim, measured_ledger_interval_clear, LedgerBodyAction,
    LedgerBodyFailure, LedgerCommitAction,
};

impl<T: IndexedBackfillTransactions> MeasuredLedger<'_, T> {
    // formal: core — The guarded MongoDB transaction and its actual outcomes reach measured_ledger_commit_action and measured_ledger_body_action. | measured_ledger_rules::measured_ledger_commit_action
    pub(super) async fn publish_interval(
        &self,
        evidence: FrozenEvidence,
        history_limit: usize,
    ) -> Result<FrozenEvidence, CaptureError> {
        let rows = (self.sources.indexed_batches)(self.sources.database);
        let expected = encode_interval(&evidence)?;
        for _ in 0..3 {
            let mut session = self
                .sources
                .database
                .client()
                .start_session()
                .await
                .map_err(|_| CaptureError::Unavailable)?;
            self.transactions
                .start(&mut session)
                .await
                .map_err(|_| CaptureError::Unavailable)?;
            let retained = match self
                .admit_interval(&rows, &expected, &evidence, history_limit, &mut session)
                .await
            {
                Ok(retained) => retained,
                Err(error) => {
                    self.transactions.abort(&mut session).await;
                    let failure = match error {
                        TransactionError::Store(error) => LedgerBodyFailure::Store(error),
                        TransactionError::Driver(error) => LedgerBodyFailure::Driver {
                            confirmed_retry: (self.sources.confirmed_retry)(&error),
                        },
                    };
                    match measured_ledger_body_action(failure) {
                        LedgerBodyAction::Refuse(error) => return Err(error),
                        LedgerBodyAction::Retry => continue,
                        LedgerBodyAction::ResolveRetained => {
                            return self.resolve_interval(&evidence).await;
                        }
                    }
                }
            };
            match measured_ledger_commit_action(self.transactions.commit(&mut session).await) {
                LedgerCommitAction::Return => return Ok(retained),
                LedgerCommitAction::Retry => continue,
                LedgerCommitAction::ResolveRetained => {
                    return self.resolve_interval(&evidence).await
                }
                LedgerCommitAction::Unavailable => return Err(CaptureError::Unavailable),
            }
        }
        self.resolve_interval(&evidence).await
    }

    // formal: core — MongoDB retained rows and exact FrozenEvidence replay precede measured_ledger_append_admission in the guarded write. | measured_ledger_rules::measured_ledger_append_admission
    async fn admit_interval(
        &self,
        rows: &Collection<Document>,
        expected: &Document,
        evidence: &FrozenEvidence,
        history_limit: usize,
        session: &mut ClientSession,
    ) -> Result<FrozenEvidence, TransactionError> {
        let generation = self
            .indexed
            .as_ref()
            .ok_or(CaptureError::Unavailable)?
            .roots
            .ready_generation(session)
            .await?;
        let scope = evidence.scope();
        let stream_id = scope.stream_id().map_err(|_| CaptureError::Corrupt)?;
        if measured_ledger_exact_coordinate(evidence.revision(), 1) {
            self.serialize_sandbox(scope, generation, session).await?;
        }
        let (history, bytes) = self
            .history_at(&stream_id, scope, session, false, true)
            .await?;
        if let Some(retained) = history
            .iter()
            .find(|entry| measured_ledger_exact_coordinate(entry.revision(), evidence.revision()))
        {
            if retained == evidence {
                return Ok(retained.clone());
            }
            return Err(CaptureError::Unavailable.into());
        }
        if !measured_ledger_append_admission(
            history.last().map(FrozenEvidence::revision),
            evidence.revision(),
            history.len(),
            MAX_REVISIONS,
        ) {
            return Err(CaptureError::Unavailable.into());
        }
        if let Some(previous) = history.last() {
            evidence
                .validate_successor(previous)
                .map_err(|_| CaptureError::Corrupt)?;
        } else {
            self.require_nonoverlap(rows, scope, session).await?;
        }
        checked_history_bytes(
            bytes,
            expected
                .get_str("payload")
                .map_err(|_| CaptureError::Corrupt)?
                .len(),
            history_limit,
        )?;
        rows.insert_one(expected.clone()).session(session).await?;
        Ok(evidence.clone())
    }

    // formal: core — MongoDB upsert supplies actual matched count and inserted ID presence to measured_ledger_interval_claim. | measured_ledger_rules::measured_ledger_interval_claim
    async fn serialize_sandbox(
        &self,
        scope: &EvidenceScope,
        generation: u64,
        session: &mut ClientSession,
    ) -> Result<(), TransactionError> {
        let generation = i64::try_from(generation).map_err(|_| CaptureError::Corrupt)?;
        let id = format!("window-admission:{}:{}", generation, scope.sandbox_id);
        let changed = self
            .sources
            .database
            .collection::<Document>(self.sources.manifests)
            .update_one(
                doc! {"_id":id, "generation":generation,"kind":"window_admission",
                "sandbox_id":&scope.sandbox_id,"schema_version":1_i64},
                doc! {"$inc":{"serial":1_i64}},
            )
            .upsert(true)
            .session(session)
            .await?;
        if !measured_ledger_interval_claim(changed.matched_count, changed.upserted_id.is_some()) {
            return Err(CaptureError::Unavailable.into());
        }
        Ok(())
    }

    // formal: core — MongoDB uses the bounds from measured_ledger_interval_bounds and passes both query results to measured_ledger_interval_clear. | measured_ledger_rules::measured_ledger_interval_clear
    async fn require_nonoverlap(
        &self,
        rows: &Collection<Document>,
        scope: &EvidenceScope,
        session: &mut ClientSession,
    ) -> Result<(), TransactionError> {
        let (from, to, from_seconds, to_seconds) =
            measured_ledger_interval_bounds(scope.from_ms, scope.to_ms)
                .ok_or(CaptureError::Corrupt)?;
        let v1 = self
            .sources
            .rows
            .find_one(doc! {
                "sandbox_id": &scope.sandbox_id, "revision":1_i64,
                "$or": [{"window_id": &scope.window_id},
                    {"window_seconds": {"$elemMatch": {"$gte":from_seconds, "$lt":to_seconds}}}]
            })
            .session(&mut *session)
            .await?;
        let v2 = rows
            .find_one(doc! {
                "sandbox_id": &scope.sandbox_id, "revision":1_i64,
                "$or": [{"window_id":&scope.window_id},{"from_ms":{"$lt":to},"to_ms":{"$gt":from}}]
            })
            .session(session)
            .await?;
        if !measured_ledger_interval_clear(v1.is_some(), v2.is_some()) {
            return Err(CaptureError::Unavailable.into());
        }
        Ok(())
    }

    // formal: core — MongoDB snapshot readback uses measured_ledger_exact_coordinate and exact retained FrozenEvidence equality. | measured_ledger_rules::measured_ledger_exact_coordinate
    async fn resolve_interval(
        &self,
        evidence: &FrozenEvidence,
    ) -> Result<FrozenEvidence, CaptureError> {
        let scope = evidence.scope();
        let mut session = self
            .sources
            .database
            .client()
            .start_session()
            .snapshot(true)
            .await
            .map_err(|_| CaptureError::Unavailable)?;
        let (history, _) = self
            .history(
                &scope.stream_id().map_err(|_| CaptureError::Corrupt)?,
                scope,
                &mut session,
            )
            .await?;
        history
            .iter()
            .find(|entry| measured_ledger_exact_coordinate(entry.revision(), evidence.revision()))
            .filter(|entry| *entry == evidence)
            .cloned()
            .ok_or(CaptureError::Unavailable)
    }
}

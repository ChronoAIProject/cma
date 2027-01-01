//! Bind measured backfill to the existing guarded CMA transactions.

use super::{model::Certification, CaptureError, IndexedCustody};
use crate::store::{
    sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome},
    transaction_terminal::GuardedTerminal as _,
};
use cma_usage::{
    measured_index::backfill::{IndexedBackfill, IndexedBackfillTransactions},
    measured_index_backfill_rules::IndexedBackfillCommit,
};
use mongodb::{error::Error, ClientSession};

pub(in crate::store::measured_capture) struct TransactionHooks;

#[async_trait::async_trait]
impl IndexedBackfillTransactions for TransactionHooks {
    // formal: blocked — The MongoDB ClientSession uses the existing guarded transaction start before the Usage backfill page rule can read originals. | indexed_custody_matches_exhaustive_and_refuses_missing_projection_before_freeze
    async fn start(&self, session: &mut ClientSession) -> Result<(), Error> {
        start_transaction(session).await
    }

    // formal: blocked — The MongoDB ClientSession keeps the existing guarded abort on a refused backfill. | indexed_custody_matches_exhaustive_and_refuses_missing_projection_before_freeze
    async fn abort(&self, session: &mut ClientSession) {
        let _ = session.abort_guarded().await;
    }

    // formal: blocked — The MongoDB ClientSession returns its actual outcome to the existing callback for the Usage measured_index_backfill_committed rule. | indexed_capture_retries_from_a_fresh_snapshot_after_manifest_conflict
    async fn commit(&self, session: &mut ClientSession) -> IndexedBackfillCommit {
        backfill_commit_outcome(commit_transaction(session).await)
    }
}

// formal: blocked — Match the actual Kit Mongo commit resolution and pass its disposition to the Usage measured_index_backfill_committed rule. | measured_backfill_preserves_all_driver_commit_outcomes
fn backfill_commit_outcome(outcome: CommitOutcome) -> IndexedBackfillCommit {
    match outcome {
        CommitOutcome::Committed => IndexedBackfillCommit::Committed,
        CommitOutcome::Retry(_) => IndexedBackfillCommit::Retry,
        CommitOutcome::Unknown(_) => IndexedBackfillCommit::Unknown,
        CommitOutcome::Failed(_) => IndexedBackfillCommit::Failed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cma_usage::measured_index_backfill_rules::measured_index_backfill_committed;

    #[test]
    fn measured_backfill_preserves_all_driver_commit_outcomes() {
        let committed = backfill_commit_outcome(CommitOutcome::Committed);
        let retry = backfill_commit_outcome(CommitOutcome::Retry(Error::custom("confirmed retry")));
        let unknown = backfill_commit_outcome(CommitOutcome::Unknown(Error::custom("lost reply")));
        let failed = backfill_commit_outcome(CommitOutcome::Failed(Error::custom("failed")));

        assert_eq!(committed, IndexedBackfillCommit::Committed);
        assert_eq!(retry, IndexedBackfillCommit::Retry);
        assert_eq!(unknown, IndexedBackfillCommit::Unknown);
        assert_eq!(failed, IndexedBackfillCommit::Failed);
        assert_eq!(
            measured_index_backfill_committed(unknown, (11, false)),
            None
        );
    }
}

impl IndexedCustody {
    // formal: no decision — Borrow the existing writer and the same database client.
    fn index_backfill(&self) -> IndexedBackfill<'_, TransactionHooks> {
        IndexedBackfill {
            writer: self.index_writer(),
            client: self.database.client(),
            transactions: TransactionHooks,
        }
    }

    // formal: blocked — MongoDB and the guarded session supply the original page to the Usage measured_index_backfill_page rule. | indexed_custody_matches_exhaustive_and_refuses_missing_projection_before_freeze
    pub(in crate::store::measured_capture) async fn advance(
        &self,
    ) -> Result<(u64, bool), CaptureError> {
        self.index_backfill().advance().await
    }

    // formal: blocked — MongoDB snapshot rows reach the Usage measured_index_certified_stream rule through the original transaction. | indexed_custody_matches_exhaustive_and_refuses_missing_projection_before_freeze
    pub(in crate::store::measured_capture) async fn certify(
        &self,
    ) -> Result<Certification, CaptureError> {
        self.index_backfill().certify().await
    }

    // formal: blocked — MongoDB manifest reads and guarded writes follow the Usage measured_index_handoff rule. | sharded_index_handoff_reconciles_previous_custody_and_refuses_missing_membership
    pub(in crate::store::measured_capture) async fn begin_current(
        &self,
        expected_predecessor: Option<&str>,
    ) -> Result<(), CaptureError> {
        self.index_backfill()
            .begin_current(expected_predecessor)
            .await
    }

    #[cfg(test)]
    pub(super) async fn begin(&self) -> Result<(), CaptureError> {
        use super::{model, store_error};

        let root = model::Generation::new(1, self.writer_floor.clone())?;
        let document = model::sealed(model::ROOT_ID, root.generation, &root)?;
        let _ = self.manifests.insert_one(document).await;
        // An uncertain insert or concurrent begin is reconciled by the root.
        let mut session = self
            .database
            .client()
            .start_session()
            .snapshot(true)
            .await
            .map_err(|_| CaptureError::Unavailable)?;
        self.root(&mut session, true).await.map_err(store_error)?;
        Ok(())
    }
}

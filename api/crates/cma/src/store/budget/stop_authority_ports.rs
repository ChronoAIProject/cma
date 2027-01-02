//! Connect Usage STOP authority to the existing reads and guarded transactions.

use crate::store::sandbox_mongo::{
    commit_transaction, is_duplicate_key, is_transient, start_transaction, CommitOutcome,
    TRANSACTION_ATTEMPTS,
};
use crate::store::transaction_terminal::GuardedTerminal as _;
use cma_usage::budget_stop_authority::{
    fence_platform_stop, record_platform_stop_receipt, write_platform_stop_receipt,
    PlatformStopStore, PlatformStopTransaction,
};
use cma_usage::budget_transition_rules::BudgetTransitionCommit;
use layer2_core::budget::BudgetError;
use mongodb::ClientSession;

use super::period::{period_key, read_snapshot};
use super::{domain, ApplyError, MongoSandboxStore, DOCUMENT_SCHEMA_VERSION};

// formal: core — Pass the actual policy and root-only reads to the proved Usage authority fence. | cma_usage::budget_stop_authority_rules::budget_stop_settings_fence
pub(in crate::store) async fn fence_stop(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
) -> Result<bool, ApplyError> {
    fence_platform_stop(
        PlatformStopStore {
            settings: &store.budget_settings,
            rows: &store.model_budget,
            schema_version: DOCUMENT_SCHEMA_VERSION,
        },
        session,
        async |session: &mut ClientSession| {
            read_snapshot(&store.budget_settings, None, session)
                .await
                .map(|snapshot| snapshot.map(|value| (value.platform, value.revision)))
        },
        async |start, session: &mut ClientSession| {
            super::period_storage::read_root(&store.model_budget, start, session)
                .await
                .map(|state| state.map(|value| value.ledger))
        },
        period_key,
        domain,
        ApplyError::Driver,
    )
    .await
}

impl MongoSandboxStore {
    // formal: core — Supply the original attempt budget, backoff and guarded terminal for the Usage receipt. | cma_usage::budget_stop_authority_rules::budget_stop_receipt_commit
    pub(super) async fn record_platform_stop(&self, key: &str) -> Result<bool, BudgetError> {
        record_platform_stop_receipt(
            &self.client,
            self,
            key,
            TRANSACTION_ATTEMPTS,
            PlatformStopTransaction {
                backoff: crate::store::contention::backoff,
                start: start_transaction,
                commit: async |session: &mut ClientSession| {
                    platform_stop_commit_outcome(commit_transaction(session).await)
                },
                abort: async |session: &mut ClientSession| session.abort_guarded().await,
            },
            |store, key, session| {
                Box::pin(write_platform_stop_receipt(
                    PlatformStopStore {
                        settings: &store.budget_settings,
                        rows: &store.model_budget,
                        schema_version: DOCUMENT_SCHEMA_VERSION,
                    },
                    key,
                    session,
                    async move |session: &mut ClientSession| fence_stop(store, session).await,
                    domain,
                    ApplyError::Driver,
                ))
            },
            |error| match error {
                ApplyError::Driver(error) => {
                    let transient = is_transient(error);
                    Some((transient, !transient && is_duplicate_key(error)))
                }
                ApplyError::Domain(_) => None,
            },
        )
        .await
    }
}

// formal: blocked — Convert the MongoDB-backed cma-kit-mongo CommitResolution without changing its disposition. The result feeds the proved budget_stop_receipt_commit rule. | platform_stop_commit_projection_preserves_all_driver_outcomes
pub(super) fn platform_stop_commit_outcome(outcome: CommitOutcome) -> BudgetTransitionCommit {
    match outcome {
        CommitOutcome::Committed => BudgetTransitionCommit::Committed,
        CommitOutcome::Retry(_) => BudgetTransitionCommit::Retry,
        CommitOutcome::Unknown(_) => BudgetTransitionCommit::Unknown,
        CommitOutcome::Failed(_) => BudgetTransitionCommit::Failed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cma_usage::budget_stop_authority_rules::{
        budget_stop_receipt_commit, BudgetStopReceiptCommit,
    };
    use mongodb::error::Error;

    #[test]
    fn platform_stop_commit_projection_preserves_all_driver_outcomes() {
        let committed = platform_stop_commit_outcome(CommitOutcome::Committed);
        let retry =
            platform_stop_commit_outcome(CommitOutcome::Retry(Error::custom("confirmed abort")));
        let unknown = platform_stop_commit_outcome(CommitOutcome::Unknown(Error::custom(
            "commit reply lost",
        )));
        let failed =
            platform_stop_commit_outcome(CommitOutcome::Failed(Error::custom("definite failure")));

        assert!(matches!(committed, BudgetTransitionCommit::Committed));
        assert!(matches!(retry, BudgetTransitionCommit::Retry));
        assert!(matches!(unknown, BudgetTransitionCommit::Unknown));
        assert!(matches!(failed, BudgetTransitionCommit::Failed));
        assert!(matches!(
            budget_stop_receipt_commit(unknown),
            BudgetStopReceiptCommit::Unavailable
        ));
    }
}

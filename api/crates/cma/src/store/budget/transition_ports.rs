//! Connect Usage's budget writer to the existing guarded transaction and period codec.

use crate::store::sandbox_mongo::{
    commit_transaction, is_duplicate_key, is_transient, start_transaction, CommitOutcome,
};
use crate::store::transaction_terminal::GuardedTerminal as _;
use cma_usage::budget_transition_rules::BudgetTransitionCommit;
use cma_usage::budget_transitions::{
    persist_budget_transition, write_budget_transition, BudgetTransitionSnapshot,
    BudgetTransitionWriteError,
};
use layer2_core::budget::BudgetError;
use mongodb::bson::Document;
use mongodb::{ClientSession, Collection};

use super::counters::Counter;
use super::period::period_key;
use super::period_storage::PeriodState;
use super::{ApplyError, DOCUMENT_SCHEMA_VERSION};

// formal: core — Supply the guarded MongoDB session, retained counter fence and original period codec to Usage. | cma_usage::budget_transition_rules::budget_transition_effect
pub(super) async fn persist(
    settings: &Collection<Document>,
    rows: &Collection<Document>,
    settings_revision: u64,
    expected: Option<u64>,
    state: &PeriodState,
) -> Result<bool, BudgetError> {
    let snapshot = BudgetTransitionSnapshot {
        settings,
        rows,
        schema_version: DOCUMENT_SCHEMA_VERSION,
        settings_revision,
        expected,
        ledger: &state.ledger,
        counters: state.counters.as_deref(),
    };
    persist_budget_transition(
        rows,
        start_transaction,
        async |session: &mut ClientSession| {
            write_budget_transition(
                snapshot,
                session,
                async |rows, counters: &[Counter], session: &mut ClientSession| {
                    super::counters::fence(rows, counters, session)
                        .await
                        .map_err(|error| match error {
                            ApplyError::Driver(error) => BudgetTransitionWriteError::Driver(error),
                            ApplyError::Domain(_) => BudgetTransitionWriteError::Unavailable,
                        })
                },
                |ledger| {
                    super::period_storage::document(&PeriodState {
                        ledger,
                        counters: state.counters.clone(),
                    })
                },
                period_key,
            )
            .await
        },
        async |session: &mut ClientSession| match commit_transaction(session).await {
            CommitOutcome::Committed => BudgetTransitionCommit::Committed,
            CommitOutcome::Retry(_) => BudgetTransitionCommit::Retry,
            CommitOutcome::Unknown(_) => BudgetTransitionCommit::Unknown,
            CommitOutcome::Failed(_) => BudgetTransitionCommit::Failed,
        },
        async |session: &mut ClientSession| session.abort_guarded().await,
        |error| {
            let transient = is_transient(error);
            (transient, !transient && is_duplicate_key(error))
        },
    )
    .await
}

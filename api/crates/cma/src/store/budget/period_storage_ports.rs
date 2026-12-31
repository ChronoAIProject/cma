//! Supply the original period key, document schema and record decoders to Usage.

use cma_usage::budget_period_storage::{self as usage, PeriodStorageError};
use layer2_core::budget::BudgetError;
use mongodb::{bson::Document, ClientSession, Collection};

use super::counters;
use super::period::period_key;
use super::{decode, domain, ApplyError, DOCUMENT_SCHEMA_VERSION};

pub(super) use cma_usage::budget_period_storage::PeriodState;

// formal: core — Supply the original period key formatter and schema version to the Usage codec. | cma_usage::budget_period_storage_rules::budget_period_encoded_root_balances
pub(super) fn document(state: &PeriodState) -> Result<Document, BudgetError> {
    state.document(DOCUMENT_SCHEMA_VERSION, period_key)
}

// formal: core — Supply the bounded root read and original codec to Usage. | cma_usage::budget_period_storage_rules::budget_period_root_identity
pub(super) async fn read_root(
    rows: &Collection<Document>,
    start: u64,
    session: &mut ClientSession,
) -> Result<Option<PeriodState>, ApplyError> {
    usage::read_root(
        rows,
        start,
        session,
        period_key,
        crate::store::stale_turns::find_with_proof_budget,
        decode,
    )
    .await
    .map_err(|error| match error {
        PeriodStorageError::Driver(error) => ApplyError::Driver(error),
        PeriodStorageError::Decode(error) => error,
        PeriodStorageError::Unavailable => domain(BudgetError::Unavailable),
    })
}

// formal: core — Supply original same-session root and counter decoders to the Usage read. | cma_usage::budget_period_storage_rules::budget_period_counter_totals
pub(super) async fn read(
    rows: &Collection<Document>,
    start: u64,
    session: &mut ClientSession,
) -> Result<Option<PeriodState>, ApplyError> {
    usage::read(
        rows,
        start,
        session,
        period_key,
        crate::store::stale_turns::find_with_proof_budget,
        decode,
        counters::decode,
    )
    .await
    .map_err(|error| match error {
        PeriodStorageError::Driver(error) => ApplyError::Driver(error),
        PeriodStorageError::Decode(error) => error,
        PeriodStorageError::Unavailable => domain(BudgetError::Unavailable),
    })
}

// formal: core — Supply the original decoders and period key for the same-session batched Usage read. | cma_usage::budget_period_storage_rules::budget_period_batch_root
pub(super) async fn read_batched(
    rows: &Collection<Document>,
    start: u64,
    session: &mut ClientSession,
) -> Result<Option<PeriodState>, ApplyError> {
    usage::read_batched(rows, start, session, period_key, decode, counters::decode)
        .await
        .map_err(|error| match error {
            PeriodStorageError::Driver(error) => ApplyError::Driver(error),
            PeriodStorageError::Decode(error) => error,
            PeriodStorageError::Unavailable => domain(BudgetError::Unavailable),
        })
}

// formal: core — Supply the original root and counter decoder to the configured non-session Usage read. | cma_usage::budget_period_storage_rules::budget_period_root_identity
pub(super) async fn read_plain(
    rows: &Collection<Document>,
    start: u64,
    batched: bool,
) -> Result<Option<PeriodState>, BudgetError> {
    usage::read_plain(rows, start, batched, period_key, decode, counters::decode).await
}

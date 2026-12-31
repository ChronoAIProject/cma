//! Supply the retained record codec and bounded MongoDB read to Usage.

use cma_usage::budget_counters::{self, CounterError};
use layer2_core::budget::BudgetError;
use mongodb::bson::Document;
use mongodb::{ClientSession, Collection};

use super::{domain, ApplyError, DOCUMENT_SCHEMA_VERSION};

pub(super) use cma_usage::budget::PLATFORM_COUNTER_COUNT as COUNT;
pub(super) use cma_usage::budget_counter_rules::BudgetCounterChange as Change;
pub(super) use cma_usage::budget_counters::{key, keys, partition, Counter, LAYOUT};

// formal: core — Supply the original document schema version for the retained counter. | cma_usage::budget_counter_rules::budget_counter_key_bytes
pub(super) fn document(counter: &Counter) -> Result<Document, ApplyError> {
    counter.document(DOCUMENT_SCHEMA_VERSION).map_err(domain)
}

// formal: core — Supply the existing budget record decoder and validate the actual counter in Usage. | cma_usage::budget_counter_rules::budget_counter_row_admitted
pub(super) fn decode(document: &Document, start: u64) -> Result<Counter, ApplyError> {
    Counter::decode(document, start, super::decode).map_err(|error| match error {
        CounterError::Driver(error) => ApplyError::Driver(error),
        CounterError::Decode(error) => error,
        CounterError::Unavailable => domain(BudgetError::Unavailable),
    })
}

// formal: core — Perform the same bounded proof-budget read and pass its actual decoded row to Usage. | cma_usage::budget_counter_rules::budget_counter_row_admitted
pub(super) async fn read_one(
    rows: &Collection<Document>,
    start: u64,
    shard: u16,
    session: &mut ClientSession,
) -> Result<Counter, ApplyError> {
    budget_counters::read_one(
        rows,
        start,
        shard,
        session,
        crate::store::stale_turns::find_with_proof_budget,
        super::decode,
    )
    .await
    .map_err(|error| match error {
        CounterError::Driver(error) => ApplyError::Driver(error),
        CounterError::Decode(error) => error,
        CounterError::Unavailable => domain(BudgetError::Unavailable),
    })
}

// formal: core — Preserve the schema version and original session for the proved counter replacement. | cma_usage::budget_counter_rules::budget_counter_revision
pub(super) async fn save(
    rows: &Collection<Document>,
    counter: &Counter,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    budget_counters::save(rows, counter, DOCUMENT_SCHEMA_VERSION, session)
        .await
        .map_err(|error| match error {
            CounterError::Driver(error) => ApplyError::Driver(error),
            CounterError::Unavailable => domain(BudgetError::Unavailable),
            CounterError::Decode(impossible) => match impossible {},
        })
}

// formal: core — Supply the actual retained counter snapshot and transaction to the Usage fence. | cma_usage::budget_counter_rules::budget_counter_fence_matches
pub(super) async fn fence(
    rows: &Collection<Document>,
    counters: &[Counter],
    session: &mut ClientSession,
) -> Result<bool, ApplyError> {
    budget_counters::fence(rows, counters, session)
        .await
        .map_err(|error| match error {
            CounterError::Driver(error) => ApplyError::Driver(error),
            CounterError::Unavailable => domain(BudgetError::Unavailable),
            CounterError::Decode(impossible) => match impossible {},
        })
}

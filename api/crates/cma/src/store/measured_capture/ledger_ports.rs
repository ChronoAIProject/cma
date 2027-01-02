//! Bind the measured ledger to CMA's collections and transaction guards.

use super::{indexed::IndexedCustody, indexed::TransactionHooks, CaptureError, MeasuredCapture};
use crate::store::{
    durability::majority_collection,
    migrations::{
        measured_batches,
        measured_index::{BATCHES, MANIFESTS},
    },
    sandbox_mongo::is_confirmed_body_retry,
    sandbox_usage,
};
pub(crate) use cma_usage::measured_index::ledger::{
    ExactPeriodReadRequest, FreezeRequest, PeriodReadRequest, ReadRequest, SelectedWindow,
};
use cma_usage::{
    measured_index::{
        ledger::{decode, LedgerSources, MeasuredLedger as UsageLedger},
        preview::Positions,
        root_store::store_error,
    },
    sandbox_metrics::measured_evidence::batch::{EvidenceScope, FrozenEvidence},
};
use futures_util::future::BoxFuture;
use mongodb::{bson::Document, ClientSession, Collection, Database};

#[cfg(test)]
use cma_usage::measured_index::ledger::{
    checked_history_bytes, MAX_BATCH_PAYLOAD, MAX_HISTORY_BYTES,
};
#[cfg(test)]
use mongodb::bson::doc;

#[path = "ledger/receipt_sources.rs"]
mod receipt_sources;

pub(crate) struct MeasuredLedger {
    database: Database,
    rows: Collection<Document>,
    indexed: Option<IndexedCustody>,
}

impl MeasuredLedger {
    // formal: blocked — MongoDB Database supplies the original majority custody collection for the Usage ledger. | measured_batches_are_immutable_and_corrections_are_idempotent_across_clients
    pub(crate) fn new(database: &Database) -> Self {
        Self {
            database: database.clone(),
            rows: majority_collection(database, measured_batches::COLLECTION),
            indexed: None,
        }
    }

    // formal: no decision — Attach the original indexed custody handle.
    pub(super) fn with_indexed(mut self, indexed: IndexedCustody) -> Self {
        self.indexed = Some(indexed);
        self
    }

    // formal: blocked — MongoDB collections and BSON decoders supply the original inputs to the Usage ledger rules. | measured_batches_are_immutable_and_corrections_are_idempotent_across_clients
    fn usage_ledger(&self) -> UsageLedger<'_, TransactionHooks> {
        UsageLedger {
            sources: LedgerSources {
                database: &self.database,
                rows: &self.rows,
                indexed_batches: |database| majority_collection(database, BATCHES),
                manifests: MANIFESTS,
                usage_states: sandbox_usage::STATES,
                usage_events: sandbox_usage::EVENTS,
                decode_state: |row| {
                    sandbox_usage::read_state(row).map_err(|_| CaptureError::Corrupt)
                },
                decode_event: |row| {
                    sandbox_usage::read_event(row).map_err(|_| CaptureError::Corrupt)
                },
                legacy_positions,
                confirmed_retry: is_confirmed_body_retry,
            },
            indexed: self.indexed.as_ref().map(IndexedCustody::index_reader),
            transactions: TransactionHooks,
        }
    }

    // formal: blocked — MongoDB snapshot binding delegates freeze admission to the Usage ledger and its measured_ledger_append_admission rule. | measured_batches_are_immutable_and_corrections_are_idempotent_across_clients
    pub(super) async fn freeze(
        &self,
        request: FreezeRequest,
    ) -> Result<FrozenEvidence, CaptureError> {
        self.usage_ledger().freeze(request).await
    }

    // formal: blocked — MongoDB snapshot binding delegates the exact revision read to the Usage ledger. | measured_batches_are_immutable_and_corrections_are_idempotent_across_clients
    pub(super) async fn read(&self, request: ReadRequest) -> Result<FrozenEvidence, CaptureError> {
        self.usage_ledger().read(request).await
    }

    // formal: blocked — MongoDB snapshot binding delegates period admission to the Usage ledger and its measured_ledger_period_bounds rule. | measured_batches_are_immutable_and_corrections_are_idempotent_across_clients
    pub(crate) async fn read_period(
        &self,
        request: PeriodReadRequest,
    ) -> Result<Vec<FrozenEvidence>, CaptureError> {
        self.usage_ledger().read_period(request).await
    }

    // formal: blocked — MongoDB snapshot binding delegates exact selection to the Usage ledger and its measured_ledger_period_selection rule. | measured_batches_are_immutable_and_corrections_are_idempotent_across_clients
    pub(crate) async fn read_exact_period(
        &self,
        request: ExactPeriodReadRequest,
    ) -> Result<Vec<FrozenEvidence>, CaptureError> {
        self.usage_ledger().read_exact_period(request).await
    }

    #[cfg(test)]
    // formal: blocked — MongoDB fixture delegates freeze with the literal byte cap to measured_ledger_history_bytes. | measured_batches_are_immutable_and_corrections_are_idempotent_across_clients
    async fn freeze_with_history_limit(
        &self,
        request: FreezeRequest,
        history_limit: usize,
    ) -> Result<FrozenEvidence, CaptureError> {
        self.usage_ledger()
            .freeze_with_history_limit(request, history_limit)
            .await
    }
}

// formal: blocked — MongoDB ClientSession preserves the original exhaustive read through measured_preview_scan. | measured_batches_are_immutable_and_corrections_are_idempotent_across_clients
fn legacy_positions<'a>(
    database: &'a Database,
    session: &'a mut ClientSession,
    row_limit: usize,
) -> BoxFuture<'a, Result<Positions, CaptureError>> {
    Box::pin(async move {
        MeasuredCapture::new(database)
            .read_positions(session, row_limit)
            .await
    })
}

#[cfg(test)]
#[path = "ledger/tests.rs"]
mod tests;

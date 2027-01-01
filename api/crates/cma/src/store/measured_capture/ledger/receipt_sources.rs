use super::*;
use cma_usage::{measured_receipt_at, MeasuredReceiptHistory};
use layer2_core::sandbox_metrics::ReceiptQuery;

impl MeasuredLedger {
    // formal: core — Pass the existing majority collections and caller session to the Usage
    // receipt lookup. | receipt_query_plan::receipt_window_query | receipt_window::window_decision
    pub(crate) async fn receipt_at(
        &self,
        owner: &str,
        sandbox: &str,
        query: ReceiptQuery,
        session: &mut ClientSession,
    ) -> Result<Option<FrozenEvidence>, CaptureError> {
        let indexed = majority_collection::<Document>(
            &self.database,
            crate::store::migrations::measured_index::BATCHES,
        );
        measured_receipt_at(self, &self.rows, &indexed, owner, sandbox, query, session).await
    }
}

impl MeasuredReceiptHistory for MeasuredLedger {
    type Error = CaptureError;

    // formal: no decision — Construct the unavailable result for the receipt reader.
    fn unavailable() -> Self::Error {
        CaptureError::Unavailable
    }

    // formal: no decision — Construct the corrupt result for the receipt reader.
    fn corrupt() -> Self::Error {
        CaptureError::Corrupt
    }

    // formal: blocked — MongoDB BSON decoding delegates row admission to measured_ledger_schema. | measured_batches_are_immutable_and_corrections_are_idempotent_across_clients
    fn decode(&self, row: &Document) -> Result<FrozenEvidence, Self::Error> {
        decode(row)
    }

    // formal: blocked — MongoDB ClientSession delegates the original indexed snapshot to measured_ledger_history_row. | measured_batches_are_immutable_and_corrections_are_idempotent_across_clients
    fn history<'a>(
        &'a self,
        stream: &'a str,
        scope: &'a EvidenceScope,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<Vec<FrozenEvidence>, Self::Error>> {
        Box::pin(async move {
            self.usage_ledger()
                .history_at(stream, scope, session, true, true)
                .await
                .map(|(history, _)| history)
                .map_err(store_error)
        })
    }
}

use super::*;
use cma_usage::{measured_receipt_at, MeasuredReceiptHistory};
use futures_util::future::BoxFuture;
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

    fn unavailable() -> Self::Error {
        CaptureError::Unavailable
    }

    fn corrupt() -> Self::Error {
        CaptureError::Corrupt
    }

    fn decode(&self, row: &Document) -> Result<FrozenEvidence, Self::Error> {
        decode(row)
    }

    fn history<'a>(
        &'a self,
        stream: &'a str,
        scope: &'a EvidenceScope,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<Vec<FrozenEvidence>, Self::Error>> {
        Box::pin(async move {
            self.history_at(stream, scope, session, true, true)
                .await
                .map(|(history, _)| history)
                .map_err(super::super::indexed::store_error)
        })
    }
}

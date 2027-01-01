use super::*;
use crate::store::measured_capture::ledger::MeasuredLedger;
use cma_usage::{ReceiptLiveOwner, ReceiptSources};
use futures_util::future::BoxFuture;
use layer2_core::sandbox_metrics::{FrozenEvidenceReceipt, ReceiptQuery, Scope};
use mongodb::{options::ReadConcern, ClientSession};

impl ReportingStore {
    // formal: blocked — Give the timer, the circuit and the snapshot sources to the receipt read of Usage. | MongoDB driver | Usage proves the allocation key and the retained owner. This function passes the scope, the Sandbox and the query unchanged. | store::measured_capture::ledger::tests::measured_batches_are_immutable_and_corrections_are_idempotent_across_clients
    pub(super) async fn read_usage_receipt(
        &self,
        scope: &Scope,
        sandbox: &str,
        query: ReceiptQuery,
    ) -> Result<Option<FrozenEvidenceReceipt>> {
        self.persistence
            .read_usage_receipt(
                scope,
                sandbox,
                query,
                self.view_policy.receipts_enabled,
                || {
                    let timer = self.time_read("usage_receipt")?;
                    self.check_circuit(now())?;
                    Ok(timer)
                },
                self,
            )
            .await
    }
}

impl ReceiptSources for ReportingStore {
    // formal: blocked — Read the Sandbox owner under the snapshot of the caller and tell a missing row from an unreadable owner. | MongoDB driver | Usage proves the choice between the live and the retained owner. This function reads one row and its owner field. | store::measured_capture::ledger::tests::measured_batches_are_immutable_and_corrections_are_idempotent_across_clients
    fn live_owner<'a>(
        &'a self,
        sandbox: &'a str,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<ReceiptLiveOwner>> {
        Box::pin(async move {
            let current = self
                .collection("sandboxes")
                .find_one(doc! {"_id": sandbox})
                .projection(doc! {"owner":1})
                .max_time(DB_DEADLINE)
                .read_concern(ReadConcern::snapshot())
                .session(session)
                .await
                .map_err(unavailable)?;
            Ok(match current.as_ref() {
                None => ReceiptLiveOwner::Absent,
                Some(row) => match row.get_str("owner") {
                    Ok(owner) => ReceiptLiveOwner::Owner(owner.to_owned()),
                    Err(_) => ReceiptLiveOwner::Unreadable,
                },
            })
        })
    }

    // formal: blocked — Read the measured ledger with the verified owner and the original query. | MongoDB driver | Usage supplies the owner. This function maps a ledger error to unavailable and wraps the evidence. | store::measured_capture::ledger::tests::measured_batches_are_immutable_and_corrections_are_idempotent_across_clients
    fn measured<'a>(
        &'a self,
        owner: &'a str,
        sandbox: &'a str,
        query: ReceiptQuery,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<Option<FrozenEvidenceReceipt>>> {
        Box::pin(async move {
            let evidence = MeasuredLedger::new(&self.db)
                .receipt_at(owner, sandbox, query, session)
                .await
                .map_err(unavailable)?;
            evidence
                .as_ref()
                .map(FrozenEvidenceReceipt::try_from)
                .transpose()
        })
    }
}

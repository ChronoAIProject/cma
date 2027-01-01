use super::*;
use crate::store::measured_capture::ledger::MeasuredLedger;
use cma_usage::{ReceiptLiveOwner, ReceiptSources};
use futures_util::future::BoxFuture;
use layer2_core::sandbox_metrics::{FrozenEvidenceReceipt, ReceiptQuery, Scope};
use mongodb::{options::ReadConcern, ClientSession};

impl ReportingStore {
    // formal: core — The timer, circuit and snapshot sources implement the Usage authority plan.
    // | receipt_authority::allocation_receipt_key | receipt_authority::retained_receipt_owner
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
    // formal: core — MongoDB's exact snapshot row supplies absent, unreadable or the stored owner.
    // | receipt_authority::retained_receipt_owner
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

    // formal: core — Read the measured ledger using the verified owner and original query.
    // | receipt_authority::retained_receipt_owner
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

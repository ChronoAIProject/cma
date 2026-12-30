use super::*;
use crate::store::measured_capture::ledger::MeasuredLedger;
use cma_usage::report_authority_rules::receipt_owner_matches;
use layer2_core::sandbox_metrics::{FrozenEvidenceReceipt, ReceiptQuery, Scope};
use mongodb::options::ReadConcern;

impl ReportingStore {
    pub(super) async fn read_usage_receipt(
        &self,
        scope: &Scope,
        sandbox: &str,
        query: ReceiptQuery,
    ) -> Result<Option<FrozenEvidenceReceipt>> {
        if !self.view_policy.receipts_enabled {
            return Err(MetricsError::ReceiptsDisabled);
        }
        let _timer = self.time_read("usage_receipt")?;
        let mut session = self.snapshot().await?;
        let mut filter = doc! {"_id":sandbox};
        if !scope.admin {
            filter.insert("owner", &scope.principal);
        }
        let allocation = self
            .collection(super::super::sandbox_usage::STATES)
            .find_one(filter)
            .projection(doc! {"owner":1})
            .max_time(DB_DEADLINE)
            .read_concern(ReadConcern::snapshot())
            .session(&mut session)
            .await
            .map_err(unavailable)?
            .ok_or(MetricsError::NotFound)?;
        let owner = allocation.get_str("owner").map_err(unavailable)?;
        let current = self
            .collection("sandboxes")
            .find_one(doc! {"_id":sandbox})
            .projection(doc! {"owner":1})
            .max_time(DB_DEADLINE)
            .read_concern(ReadConcern::snapshot())
            .session(&mut session)
            .await
            .map_err(unavailable)?;
        // Retired history remains readable while retained usage owns it. A
        // live Sandbox whose ownership changed cannot attest to the old scope.
        let live_owner = current.as_ref().map(|row| row.get_str("owner").ok());
        if !receipt_owner_matches(owner, live_owner) {
            return Err(MetricsError::NotFound);
        }
        let evidence = MeasuredLedger::new(&self.db)
            .receipt_at(owner, sandbox, query, &mut session)
            .await
            .map_err(unavailable)?;
        evidence
            .as_ref()
            .map(FrozenEvidenceReceipt::try_from)
            .transpose()
    }
}

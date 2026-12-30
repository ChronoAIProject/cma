use super::completion_rules::{completion_authority, completion_receipt, settlement_phase};
use super::*;

impl<S: MigrationStep> Ledger<S> {
    // formal: blocked — Settle an ordinary attempt through the original transaction. | migration_contract::completion_checks_lease_and_receipt_before_publishing_manifest
    pub async fn finish(&self, lease: &Lease, outcome: Result<i64>) -> Result<()> {
        self.finish_inner(lease, outcome, None).await
    }

    // Only the abort continuation can settle: either before dispatch, or after
    // an acknowledged terminal command. Lease expiry never proves either case.
    // formal: blocked — Settle the exact barrier for the dispatch phase through the original transaction. | migration_contract::settlement_checks_dispatch_and_preserves_the_failed_receipt
    pub async fn settle_abort(
        &self,
        lease: &Lease,
        dispatched: bool,
        reason: &'static str,
    ) -> Result<()> {
        self.finish_inner(lease, Err(reason), Some(settlement_phase(dispatched)))
            .await
    }

    // formal: blocked — Settle barrier and lease before receipt and manifest writes, and reconcile uncertain commits. | migration_contract::completion_checks_lease_and_receipt_before_publishing_manifest
    async fn finish_inner(
        &self,
        lease: &Lease,
        outcome: Result<i64>,
        abort_state: Option<&'static str>,
    ) -> Result<()> {
        let mut session = self
            .client
            .start_session()
            .await
            .map_err(|_| "migration session unavailable")?;
        S::start_transaction(&mut session)
            .await
            .map_err(|_| "migration transaction unavailable")?;
        let barrier = self.abort_barrier(Some(&mut session)).await?;
        let barrier_state = barrier.as_ref().map(|row| row.get_str("state").ok());
        let settlement = completion_authority(abort_state, barrier_state)?;
        let mut owned = Self::owned(lease);
        if let Some(state) = settlement {
            let result = self
                .rows
                .update_one(
                    self.abort_filter(lease, state),
                    doc! {"$set":{"state":"settled"}},
                )
                .session(&mut session)
                .await
                .map_err(|_| "destructive operation settlement unavailable")?;
            rules::require_one_match(
                result.matched_count,
                "destructive operation settlement lost",
            )?;
            // The durable barrier prevents handoff even after expiry. The sole
            // dispatching continuation may finish once its effect has settled.
            owned.remove("$expr");
        }
        let result = self
            .rows
            .update_one(owned, vec![doc! {"$set":{"expires_at":"$$NOW"}}])
            .session(&mut session)
            .await
            .map_err(|_| "migration completion lease unavailable")?;
        rules::require_one_match(
            result.matched_count,
            "migration lease lost before completion",
        )?;
        let receipt = completion_receipt(outcome);
        let result = self
            .rows
            .update_one(
                doc! {"_id":&lease.attempt,"schema":1_i64,
                "kind":"attempt","fence":lease.fence,"outcome":"running",
                "migration":self.step.id(),"checksum":self.step.checksum()},
                doc! {"$set":{"outcome":receipt.status,"changed":receipt.changed,"reason":receipt.reason},
                "$currentDate":{"finished_at":true}},
            )
            .session(&mut session)
            .await
            .map_err(|_| "migration receipt unavailable")?;
        rules::require_one_match(result.matched_count, "migration attempt drift")?;
        if receipt.changed.is_some() {
            let result = self
                .rows
                .update_one(
                    doc! {"_id":manifest_id(self.step.id()),"schema":1_i64,
                    "checksum":self.step.checksum(),"completed":false},
                    doc! {"$set":{"completed":true,"completion_attempt":&lease.attempt}},
                )
                .session(&mut session)
                .await
                .map_err(|_| "migration completion unavailable")?;
            rules::require_one_match(result.matched_count, "migration completion drift")?;
        }
        match S::commit_transaction(&mut session).await {
            CommitResolution::Committed => (),
            CommitResolution::Unknown(_) => {
                let found = self
                    .read_at(
                        session.operation_time(),
                        doc! {"_id":&lease.attempt,
                        "schema":1_i64,"kind":"attempt","migration":self.step.id(),
                        "checksum":self.step.checksum(),"fence":lease.fence,
                        "outcome":receipt.status,"changed":receipt.changed,"reason":receipt.reason},
                    )
                    .await?;
                if found.is_none() {
                    return Err("migration completion commit unknown; inspect status");
                }
            }
            _ => return Err("migration completion transaction failed"),
        }
        Ok(())
    }
}

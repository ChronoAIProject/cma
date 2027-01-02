//! A scheduling claim and its materialized writes share one commit boundary.
use crate::controlled_report_update::{controlled_report_update, ControlledWrite};
use crate::sandbox_metrics::Result;
use crate::{pool::DB_DEADLINE, transaction_scope as tx, ReportingStore};
use mongodb::bson::Document;

impl ReportingStore {
    // formal: core — MongoDB rolls back a failed write or fence in the proved batch plan. | controlled_report_update::controlled_report_update
    pub async fn controlled_updates(
        &self,
        key: &str,
        holder: &str,
        collection: &str,
        updates: Vec<Document>,
    ) -> Result<()> {
        self.controlled_updates_with_circuit(key, holder, collection, updates, || Ok(()))
            .await
    }

    // formal: core — The supplied circuit runs after the proved batch plan and before MongoDB starts the transaction. | controlled_report_update::controlled_report_update
    pub async fn controlled_updates_with_circuit(
        &self,
        key: &str,
        holder: &str,
        collection: &str,
        updates: Vec<Document>,
        check_circuit: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        let steps = controlled_report_update(updates.len(), key, holder, collection)?;
        check_circuit()?;
        tx::run(
            &self.client,
            (self, &steps, &updates),
            |&(store, steps, updates), session| {
                Box::pin(async move {
                    for step in steps {
                        match step {
                            ControlledWrite::Apply { collection } => {
                                store
                                    .bulk_updates_with_deadline(
                                        collection,
                                        updates.clone(),
                                        Some(&mut *session),
                                        DB_DEADLINE,
                                    )
                                    .await?;
                            }
                            ControlledWrite::Fence { key, holder } => {
                                // Takeover must conflict with this write on each retry.
                                store
                                    .fence_control_transaction(key, holder, session)
                                    .await?;
                            }
                        }
                    }
                    Ok(())
                })
            },
            self.transaction_policy,
        )
        .await
    }
}

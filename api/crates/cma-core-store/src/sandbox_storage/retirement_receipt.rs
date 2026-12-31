//! Majority readback of the exact retirement receipt.

use std::future::Future;

use crate::CoreStore;
use cma_kit_mongo::retry::contention_backoff;
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::{bson::Document, options::ReadConcern};

pub mod rules;
pub use rules::TRANSACTION_ATTEMPTS;
use rules::{retirement_receipt_attempts, retirement_receipt_step, RetirementReceiptStep};

impl CoreStore {
    // formal: blocked — The MongoDB read and Tokio backoff execute the bounded receipt read plan. | MongoDB driver and Tokio timer | Decided by sandbox_storage::retirement_receipt::rules::retirement_receipt_attempts and sandbox_storage::retirement_receipt::rules::retirement_receipt_step. | retirement_receipt::an_unread_receipt_is_not_reported_as_absent
    pub fn retirement_receipt_reader(
        &self,
        predicate: Document,
    ) -> impl Future<Output = Result<Option<Document>, SandboxStoreError>> + Send + 'static {
        let parents = self.sandboxes();
        async move {
            // The committed row can become majority-visible after the reply fails.
            // Confirm the same receipt without replaying the write.
            for attempt in retirement_receipt_attempts() {
                contention_backoff(attempt).await;
                let observed = parents
                    .find_one(predicate.clone())
                    .read_concern(ReadConcern::majority())
                    .await
                    .map_err(|error| SandboxStoreError::Unavailable(error.to_string()));
                match retirement_receipt_step(observed) {
                    RetirementReceiptStep::ReadAgain => {}
                    RetirementReceiptStep::Found(row) => return Ok(Some(row)),
                    RetirementReceiptStep::Refuse(error) => return Err(error),
                }
            }
            Ok(None)
        }
    }
}

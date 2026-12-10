//! Whole-Sandbox retirement runs on the durable outbox after a local seal.

use std::{sync::Arc, time::Duration};

use crate::sandbox::native_retire::{RetireTarget, RetirementOutcome, RetirementPublication};
use crate::store::MongoSandboxStore;
use layer2_core::sandbox::reviewed_retirement::{
    ReviewedRetirementMember, ReviewedRetirementOutcome, ReviewedRetirementReceipt,
    ReviewedRetirementStore,
};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::SandboxId;

struct ReviewedRetirement<W> {
    store: Arc<MongoSandboxStore>,
    wake: W,
}

impl MongoSandboxStore {
    /// The operator service accepts a store port. Capture its Outbox wake here
    /// so the same commit checks apply to ordinary reviewed admission.
    pub(crate) fn reviewed_retirement_with_wake(
        self: &Arc<Self>,
        wake: impl Fn(&SandboxId, &RetirementOutcome) + Send + Sync + 'static,
    ) -> Arc<dyn ReviewedRetirementStore> {
        Arc::new(ReviewedRetirement {
            store: Arc::clone(self),
            wake,
        })
    }
}

#[async_trait::async_trait]
impl<W> ReviewedRetirementStore for ReviewedRetirement<W>
where
    W: Fn(&SandboxId, &RetirementOutcome) + Send + Sync,
{
    async fn admit_reviewed_retirement(
        &self,
        member: &ReviewedRetirementMember,
        now: &str,
    ) -> Result<ReviewedRetirementOutcome, SandboxStoreError> {
        self.store
            .admit_reviewed_retirement_with_wake(member, now, &self.wake)
            .await
    }

    async fn reviewed_retirement_receipt(
        &self,
        id: &SandboxId,
        batch: &str,
        member: &str,
    ) -> Result<Option<ReviewedRetirementReceipt>, SandboxStoreError> {
        self.store
            .reviewed_retirement_receipt(id, batch, member)
            .await
    }
}

/// Discovery supplies the current MongoDB Retire lease. The publication
/// transaction rechecks its fence, original seal and settlement evidence.
pub(crate) async fn resume_retirement(
    store: &MongoSandboxStore,
    target: &RetireTarget<'_>,
    now_ms: i64,
    retention: Duration,
) -> Result<RetirementPublication, SandboxStoreError> {
    store.publish_retirement(target, now_ms, retention).await
}

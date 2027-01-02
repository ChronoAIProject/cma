//! Whole-Sandbox retirement runs on the durable outbox after a local seal.

use std::{sync::Arc, time::Duration};

use crate::sandbox::native_retire::{RetireTarget, RetirementOutcome, RetirementPublication};
use crate::store::MongoSandboxStore;
use cma_operation_runner::fenced_timeout::{
    retire_sandbox::RetireSandboxPort, retire_sandbox_rules::RetireSandboxTarget,
};
use layer2_core::sandbox::reviewed_retirement::{
    ReviewedRetirementMember, ReviewedRetirementOutcome, ReviewedRetirementReceipt,
    ReviewedRetirementStore,
};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::{SandboxId, SubjectId};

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

pub(super) struct RetirementEffects<'a> {
    pub(super) store: &'a MongoSandboxStore,
    pub(super) now_ms: i64,
    pub(super) retention: Duration,
}

impl RetireSandboxPort for RetirementEffects<'_> {
    type Sandbox = SandboxId;
    type Owner = SubjectId;
    type Publication = RetirementPublication;
    type Error = SandboxStoreError;

    // formal: no decision — Forward the exact target and sweep time to the legacy seal transaction.
    async fn seal(
        &self,
        target: &RetireSandboxTarget<'_, SandboxId, SubjectId>,
    ) -> Result<(), SandboxStoreError> {
        self.store
            .seal_operator_retirement(&store_target(target), self.now_ms)
            .await
    }

    // formal: no decision — Return the existing publication result and retain the exact sweep inputs.
    async fn publish(
        &self,
        target: &RetireSandboxTarget<'_, SandboxId, SubjectId>,
    ) -> Result<RetirementPublication, SandboxStoreError> {
        resume_retirement(
            self.store,
            &store_target(target),
            self.now_ms,
            self.retention,
        )
        .await
    }
}

// formal: no decision — Borrow the selected target fields in the retirement store's representation.
fn store_target<'a>(target: &RetireSandboxTarget<'a, SandboxId, SubjectId>) -> RetireTarget<'a> {
    RetireTarget {
        sandbox_id: target.sandbox,
        owner: target.owner,
        op_id: target.operation_id,
        write_fence: target.write_fence,
    }
}

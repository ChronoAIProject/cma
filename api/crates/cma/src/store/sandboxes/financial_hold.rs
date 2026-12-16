use layer2_core::sandbox::{
    financial_admission::hold::{HoldIntent, HoldResult, LifecycleFinancialHold},
    store::{SandboxStore, SandboxStoreError},
    Sandbox,
};

use super::MongoSandboxStore;

impl MongoSandboxStore {
    pub(crate) fn attach_financial_admission_fence(&self) {
        self.financial_admission_fence
            .store(true, std::sync::atomic::Ordering::Release);
    }

    pub(in crate::store) fn financial_admission_fence_attached(&self) -> bool {
        self.financial_admission_fence
            .load(std::sync::atomic::Ordering::Acquire)
    }

    /// Change the financial decision with the same aggregate revision used by
    /// lifecycle admission. The write carries the normal metering watermark.
    pub(crate) async fn apply_financial_hold(
        &self,
        intent: HoldIntent,
        now_ms: u64,
    ) -> Result<Result<Sandbox, HoldResult>, SandboxStoreError> {
        let Some(mut sandbox) = self.get_sandbox(&intent.sandbox_id).await? else {
            return Ok(Err(HoldResult::Superseded));
        };
        let hold = match LifecycleFinancialHold::reconcile(&sandbox, intent, now_ms) {
            Ok(hold) => hold,
            // Re-read the persisted aggregate when recovering after a commit
            // whose acknowledgement was lost. The caller can finish admission.
            Err(HoldResult::AlreadyApplied) => return Ok(Ok(sandbox)),
            Err(outcome) => return Ok(Err(outcome)),
        };
        let revision = sandbox.revision;
        sandbox.revision = revision.checked_add(1).ok_or(SandboxStoreError::Conflict)?;
        sandbox.updated_at = layer2_core::now_rfc3339();
        sandbox.lifecycle.financial_hold = Some(Box::new(hold));
        sandbox
            .validate()
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        crate::store::sandbox_usage::save::save(self, revision, &sandbox, None, None).await?;
        Ok(Ok(sandbox))
    }
}

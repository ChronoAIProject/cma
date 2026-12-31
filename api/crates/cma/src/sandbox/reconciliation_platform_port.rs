//! Compose the platform spend scheduler with the durable budget ledger.

use std::{sync::Arc, time::SystemTime};

use layer2_core::{
    admission::{AdmissionCause, AdmissionRefusal},
    budget::{BudgetError, PlatformSpendLedger},
};

use super::SandboxReconciler;
use crate::store::MongoSandboxStore;
pub(crate) use cma_sandbox_ops::sandbox::reconciliation_platform::{
    PlatformSpendSchedule, PlatformSpendSweep,
};

#[async_trait::async_trait]
impl PlatformSpendSweep for MongoSandboxStore {
    // formal: blocked — Await the period and admission reads. Usage's commitment_refusal_for distinguishes SpendStop from operator-only pause and metering failure. | reconciliation_platform::records_exact_calls_and_retries_a_failed_evaluation
    async fn evaluate_platform_spend(&self, now: u64) -> Result<Option<bool>, BudgetError> {
        if self.evaluate_period(now).await?.is_none() {
            return Ok(None);
        }
        let state = self.admission_state(now).await?;
        Ok(Some(matches!(
            state.commitment_refusal_for(AdmissionCause::Continuation),
            Some(AdmissionRefusal::Budget(BudgetError::PlatformExhausted))
        )))
    }
}

impl SandboxReconciler {
    pub(crate) fn with_platform_spend(mut self, sweep: Arc<dyn PlatformSpendSweep>) -> Self {
        self.platform_spend = Some(sweep);
        self
    }

    pub(super) async fn platform_spend_stop(&self, now: SystemTime) -> bool {
        self.platform_schedule
            .stop(self.platform_spend.as_deref(), now)
            .await
    }
}

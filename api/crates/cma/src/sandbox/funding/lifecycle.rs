use std::sync::Arc;

use layer2_core::sandbox::financial_admission::hold::{FundingControl, HoldIntent, HoldResult};

use crate::store::MongoSandboxStore;

pub(in crate::sandbox) struct LifecycleControl(pub(in crate::sandbox) Arc<MongoSandboxStore>);

#[async_trait::async_trait]
impl FundingControl for LifecycleControl {
    async fn reconcile_financial_hold(&self, intent: HoldIntent) -> HoldResult {
        let now = match super::standing::wall_ms() {
            Ok(now) => now,
            Err(error) => {
                tracing::warn!(%error, "Financial hold clock unavailable");
                return HoldResult::Retryable;
            }
        };
        let id = intent.sandbox_id.clone();
        match self.0.apply_financial_hold(intent, now).await {
            Ok(Ok(sandbox)) => self.0.reconcile_financial_lifecycle(&sandbox).await,
            Ok(Err(outcome)) => outcome,
            Err(error) => {
                tracing::warn!(sandbox_id = %id, %error, "Financial hold persistence will retry");
                HoldResult::Retryable
            }
        }
    }
}

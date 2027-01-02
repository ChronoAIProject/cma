use std::{
    sync::Arc,
    time::{Duration, UNIX_EPOCH},
};

use layer1_public::rest::account_quota::{
    AccountQuota, AccountQuotaReader, DailyModelBudget, RequestRates, SandboxQuota,
};
use layer2_core::{sandbox::SandboxService, Caller};

use crate::{config::RateLimitConfig, store::MongoSandboxStore};

pub(super) struct AccountQuotaSource {
    pub(super) sandboxes: Arc<SandboxService>,
    pub(super) budgets: Arc<MongoSandboxStore>,
    pub(super) rates: RateLimitConfig,
    pub(super) sandbox_creation_services: Vec<String>,
}

#[async_trait::async_trait]
impl AccountQuotaReader for AccountQuotaSource {
    async fn read(&self, caller: &Caller) -> AccountQuota {
        let (capacity, budget) = tokio::join!(
            self.sandboxes.capacity(caller),
            self.budgets.owner_daily_budget(&caller.subject),
        );
        let sandboxes = match capacity {
            Ok(value) => Some(SandboxQuota {
                limit: value.limit,
                used: value.live,
                available: value.available,
                observed_at: value.observed_at,
            }),
            Err(_) => {
                tracing::debug!("Account Sandbox quota is unavailable");
                None
            }
        };
        let daily_model_budget = match budget {
            Ok(Some(value)) => DailyModelBudget::Active {
                limit_units: value.limit,
                available_units: value.available,
                reset_at: layer2_core::rfc3339_at(UNIX_EPOCH + Duration::from_secs(value.reset_at)),
            },
            Ok(None) => DailyModelBudget::Inactive,
            Err(_) => {
                tracing::warn!("Account daily model budget is unavailable");
                DailyModelBudget::Unavailable
            }
        };
        AccountQuota {
            sandbox_creation_services: self.sandbox_creation_services.clone(),
            sandboxes,
            daily_model_budget,
            request_rates: RequestRates {
                default_per_minute: self.rates.default_per_minute.get(),
                create_per_minute: self.rates.create_per_minute.get(),
                input_per_minute: self.rates.input_per_minute.get(),
                response_input_tier: self.rates.response_input_tier_enabled,
            },
        }
    }
}

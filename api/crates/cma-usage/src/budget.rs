//! Admission accounting, independent of customer wallets and spend providers.

use cma_types::AgentId;

#[cfg(verus_keep_ghost)]
pub use cma_platform::budget::request_model::{quote_validated, valid_fingerprint, validate_model};
#[cfg(verus_keep_ghost)]
pub use cma_platform::budget::{headroom_rule, policy_limits_rule, value_usage_rule, valued_units};
pub use cma_platform::budget::{
    owner_day_timezones, BudgetError, BudgetPolicy, BudgetSettings, OwnerBudgetPolicy,
};

pub(crate) mod daily_budget;
pub use daily_budget::{owner_daily_budget_view, OwnerDailyBudget};

mod ledger;
#[cfg(verus_keep_ghost)]
include!("budget/ledger_exports_spec.rs");
pub use ledger::OwnerBudget;
pub use ledger::TurnReservation;
pub mod parent_certification;
pub mod parent_view_rules;
#[allow(dead_code, reason = "used by reporting storage")]
pub(crate) mod stored_applied;
#[allow(dead_code, reason = "used by reporting storage")]
pub(crate) mod stored_booking_day;
#[allow(dead_code, reason = "used by reporting storage")]
pub(crate) mod stored_parent_rules;
#[allow(dead_code, reason = "used by reporting storage")]
pub(crate) mod stored_receipt;
#[allow(dead_code, reason = "used by reporting storage")]
pub(crate) mod stored_terminal;
pub use stored_terminal::PLATFORM_COUNTER_COUNT;
mod request;
pub use request::{
    ModelRequest, RequestBudget, RequestHold, RequestModelPolicy, RequestScope, RequestUsage,
};
mod period;
#[cfg(test)]
mod period_tests;
#[cfg(verus_keep_ghost)]
include!("budget/period_exports_spec.rs");
use cma_platform::budget::platform;
pub use period::{Closure, ClosureReason, CloudObservation, PlatformPeriodLedger};
pub use period::{Evaluation, Refusal};
#[cfg(test)]
mod request_tests;
mod spend;
#[cfg(verus_keep_ghost)]
include!("budget/platform_exports_spec.rs");
pub use platform::{CloudSpendPolicy, PlatformBudgetPolicy, SpendLevels};
pub use spend::{CloudObservationInput, ObservationError, PlatformSpendLedger, PlatformSpendState};
pub use spend::{OperatorAdmissionState, PlatformAdmissionState};
#[cfg(test)]
mod controls_tests;

#[cfg(test)]
mod request_rollout_tests;
#[cfg(test)]
mod tests;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BudgetStop {
    pub agent_id: AgentId,
    pub runtime_generation: u64,
    pub turn_sequence: u64,
    pub reason: BudgetError,
}

/// A replaceable persisted-usage boundary. Implementations must derive owner
/// scope from the stored Agent, never from an untrusted caller-supplied owner.
#[async_trait::async_trait]
pub trait SpendSource: Send + Sync {
    async fn stop_requested(
        &self,
        agent_id: &AgentId,
        runtime_generation: u64,
        now_seconds: u64,
    ) -> Result<Option<BudgetStop>, BudgetError>;
}

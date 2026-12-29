//! Admission accounting, independent of customer wallets and spend providers.

#[cfg(test)]
use serde::{Deserialize, Serialize};

#[cfg(not(verus_keep_ghost))]
use crate::AgentId;
#[cfg(test)]
use crate::SubjectId;

mod ledger;
#[cfg(verus_keep_ghost)]
pub use ledger::tighten_turn_policy;
#[cfg(not(verus_keep_ghost))]
pub use ledger::OwnerBudget;
pub use ledger::TurnReservation;
#[cfg(not(verus_keep_ghost))]
pub mod parent_certification;
#[cfg(not(verus_keep_ghost))]
mod request;
#[cfg(not(verus_keep_ghost))]
pub use request::{
    ModelRequest, RequestBudget, RequestHold, RequestModelPolicy, RequestScope, RequestUsage,
};
mod period;
#[cfg(test)]
mod period_tests;
#[cfg(verus_keep_ghost)]
pub use period::projected_cloud;
pub use period::{Closure, ClosureReason, CloudObservation, PlatformPeriodLedger};
#[cfg(not(verus_keep_ghost))]
pub use period::{Evaluation, Refusal};
#[cfg(test)]
mod request_tests;
#[cfg(not(verus_keep_ghost))]
mod spend;
#[cfg(not(verus_keep_ghost))]
pub use spend::{
    CloudObservationInput, ObservationError, OperatorAdmissionState, PlatformAdmissionState,
    PlatformSpendLedger, PlatformSpendState,
};
#[cfg(test)]
mod controls_tests;

#[cfg(test)]
mod request_rollout_tests;
#[cfg(test)]
mod tests;

#[cfg(verus_keep_ghost)]
pub use cma_platform::budget::{headroom_rule, valued_units};
#[cfg(not(verus_keep_ghost))]
pub use cma_platform::budget::{owner_day_timezones, BudgetSettings, OwnerBudgetPolicy};
pub use cma_platform::budget::{
    BudgetError, BudgetPolicy, CloudSpendPolicy, PlatformBudgetPolicy, SpendLevels,
};

#[cfg(not(verus_keep_ghost))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BudgetStop {
    pub agent_id: AgentId,
    pub runtime_generation: u64,
    pub turn_sequence: u64,
    pub reason: BudgetError,
}

/// A replaceable persisted-usage boundary. Implementations must derive owner
/// scope from the stored Agent, never from an untrusted caller-supplied owner.
#[cfg(not(verus_keep_ghost))]
#[async_trait::async_trait]
pub trait SpendSource: Send + Sync {
    async fn stop_requested(
        &self,
        agent_id: &AgentId,
        runtime_generation: u64,
        now_seconds: u64,
    ) -> Result<Option<BudgetStop>, BudgetError>;
}

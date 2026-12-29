//! Admission accounting, independent of customer wallets and spend providers.

use crate::AgentId;
#[cfg(test)]
use crate::SubjectId;

mod ledger;
pub use ledger::{OwnerBudget, TurnReservation};
pub mod parent_certification;
mod request;
pub use request::{
    ModelRequest, RequestBudget, RequestHold, RequestModelPolicy, RequestScope, RequestUsage,
};
mod period;
#[cfg(test)]
mod period_tests;
pub use period::{
    Closure, ClosureReason, CloudObservation, Evaluation, PlatformPeriodLedger, Refusal,
};
#[cfg(test)]
mod request_tests;
mod spend;
pub use spend::{
    CloudObservationInput, ObservationError, OperatorAdmissionState, PlatformAdmissionState,
    PlatformSpendLedger, PlatformSpendState,
};
mod spend_service;
pub use spend_service::PlatformSpendService;
#[cfg(test)]
mod controls_tests;

#[cfg(test)]
mod request_rollout_tests;
#[cfg(test)]
mod rollout_tests;
#[cfg(test)]
mod tests;

pub use cma_platform::budget::{
    BudgetError, BudgetPolicy, BudgetSettings, CloudSpendPolicy, OwnerBudgetPolicy,
    PlatformBudgetPolicy, SpendLevels,
};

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

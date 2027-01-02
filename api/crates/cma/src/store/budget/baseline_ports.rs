//! Pass the retained Agent decoder to Usage's owner budget bootstrap.

use cma_usage::budget_baseline::{recorded_owner_usage as bootstrap, BudgetBaselineError};
use layer2_core::budget::{BudgetPolicy, OwnerBudget};
use mongodb::ClientSession;

use super::{domain, ApplyError, MongoSandboxStore};

// formal: core — Supply the original owner, session and retained Agent fields to the bounded Usage scan. | cma_usage::budget_baseline_rules::budget_baseline_next_row
pub(super) async fn recorded_owner_usage(
    store: &MongoSandboxStore,
    owner: &layer2_core::SubjectId,
    policy: &BudgetPolicy,
    now: u64,
    session: &mut ClientSession,
) -> Result<OwnerBudget, ApplyError> {
    bootstrap(&store.agents, owner, policy, now, session, |document| {
        super::super::agents::read_agent(document).map(|agent| {
            agent
                .conversation
                .observations
                .usage
                .as_ref()
                .map(|usage| (usage.input_tokens, usage.output_tokens))
        })
    })
    .await
    .map_err(|error| match error {
        BudgetBaselineError::Budget(error) => domain(error),
        BudgetBaselineError::Decode(error) => ApplyError::Domain(error),
        BudgetBaselineError::Driver(error) => ApplyError::Driver(error),
    })
}

use cma_usage::budget::OwnerDailyBudget;
use cma_usage::read_owner_daily_budget;
use layer2_core::budget::BudgetError;
use layer2_core::SubjectId;
use mongodb::options::ReadConcern;

use super::{decode, owner_budget_key, period, MongoSandboxStore};
use crate::store::transaction_terminal::GuardedTerminal as _;

impl MongoSandboxStore {
    // formal: core — Read the Platform policy and Usage ledger in one MongoDB snapshot.
    // Abort the original read-only transaction before returning. | budget::daily_budget::daily_read_plan | budget::daily_budget::daily_available
    pub(crate) async fn owner_daily_budget(
        &self,
        owner: &SubjectId,
    ) -> Result<Option<OwnerDailyBudget>, BudgetError> {
        let mut session = self
            .client
            .start_session()
            .await
            .map_err(|_| BudgetError::Unavailable)?;
        session
            .start_transaction()
            .read_concern(ReadConcern::snapshot())
            .await
            .map_err(|_| BudgetError::Unavailable)?;
        let snapshot = async {
            let policy = period::read_snapshot(&self.budget_settings, Some(owner), &mut session)
                .await
                .map_err(|_| BudgetError::Unavailable)?
                .and_then(|snapshot| snapshot.owner);
            read_owner_daily_budget(
                &self.model_budget,
                &mut session,
                policy,
                period::now_seconds,
                || owner_budget_key(owner),
                |row| decode(row).map_err(|_| BudgetError::Unavailable),
            )
            .await
        }
        .await;
        // This read neither takes the admission fence nor persists a rollover.
        session
            .abort_guarded()
            .await
            .map_err(|_| BudgetError::Unavailable)?;
        snapshot.map_err(|_| BudgetError::Unavailable)
    }
}

#[cfg(test)]
use cma_usage::budget::owner_daily_budget_view as view;
#[cfg(test)]
use layer2_core::budget::{BudgetPolicy, OwnerBudget};
#[cfg(test)]
use mongodb::bson::doc;

#[cfg(test)]
#[path = "daily_read/tests.rs"]
mod tests;

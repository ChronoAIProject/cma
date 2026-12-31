use cma_usage::budget::{owner_daily_budget_view as view, OwnerDailyBudget};
use layer2_core::budget::BudgetError;
#[cfg(test)]
use layer2_core::budget::{BudgetPolicy, OwnerBudget};
use layer2_core::SubjectId;
use mongodb::{bson::doc, options::ReadConcern, ClientSession};

use super::{decode, domain, owner_budget_key, period, ApplyError, MongoSandboxStore};
use crate::store::transaction_terminal::GuardedTerminal as _;

impl MongoSandboxStore {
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
        let snapshot = self.read_daily_budget(owner, &mut session).await;
        // Read under the same snapshot without taking the admission write fence
        // or persisting a rollover, even when the accounting row is absent.
        session
            .abort_guarded()
            .await
            .map_err(|_| BudgetError::Unavailable)?;
        snapshot.map_err(|_| BudgetError::Unavailable)
    }

    async fn read_daily_budget(
        &self,
        owner: &SubjectId,
        session: &mut ClientSession,
    ) -> Result<Option<OwnerDailyBudget>, ApplyError> {
        let Some(policy) = period::read_snapshot(&self.budget_settings, Some(owner), session)
            .await?
            .and_then(|snapshot| snapshot.owner)
        else {
            return Ok(None);
        };
        let now = period::now_seconds();
        let ledger = self
            .model_budget
            .find_one(doc! {"_id": owner_budget_key(owner)})
            .session(session)
            .await
            .map_err(ApplyError::Driver)?
            .as_ref()
            .map(decode)
            .transpose()?;
        // Admission initializes missing rows from cumulative Agent usage. The
        // quota read stays bounded to the ledger and leaves that work to admission.
        view(ledger, &policy, now).map(Some).map_err(domain)
    }
}

#[cfg(test)]
mod tests;

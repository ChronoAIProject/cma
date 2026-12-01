use layer2_core::budget::{BudgetError, BudgetPolicy, OwnerBudget};
use layer2_core::SubjectId;
use mongodb::{bson::doc, options::ReadConcern, ClientSession};

use super::{decode, domain, owner_budget_key, period, ApplyError, MongoSandboxStore};
use crate::store::transaction_terminal::GuardedTerminal as _;

pub(crate) struct OwnerDailyBudget {
    pub(crate) limit: u64,
    pub(crate) available: Option<u64>,
    pub(crate) reset_at: u64,
}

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

fn view(
    ledger: Option<OwnerBudget>,
    policy: &BudgetPolicy,
    now: u64,
) -> Result<OwnerDailyBudget, BudgetError> {
    let available = ledger
        .map(|ledger| available_units(ledger, policy, now))
        .transpose()?;
    Ok(OwnerDailyBudget {
        limit: policy.owner_day_limit,
        available,
        reset_at: policy.next_reset_at(now)?,
    })
}

fn available_units(
    mut ledger: OwnerBudget,
    policy: &BudgetPolicy,
    now: u64,
) -> Result<u64, BudgetError> {
    ledger.advance(policy, now)?;
    let charged = ledger
        .spent
        .checked_add(ledger.reserved)
        .ok_or(BudgetError::Unavailable)?;
    if charged > 0
        && ledger.token_units != Some([policy.input_token_units, policy.output_token_units])
    {
        return Err(BudgetError::Unavailable);
    }
    Ok(policy.owner_day_limit.saturating_sub(charged))
}

#[cfg(test)]
mod tests;

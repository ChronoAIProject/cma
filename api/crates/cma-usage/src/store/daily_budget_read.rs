use crate::budget::daily_budget::{daily_read_plan, DailyReadPlan};
use crate::budget::{owner_daily_budget_view, BudgetError, BudgetPolicy, OwnerBudget, OwnerDailyBudget};
use mongodb::{
    bson::{doc, Document},
    ClientSession, Collection,
};

// formal: core — Apply the policy read plan before sampling the clock or querying MongoDB.
// Use the caller's session and codec, then apply the daily budget rule. | budget::daily_budget::daily_read_plan | budget::daily_budget::daily_available
pub async fn read_owner_daily_budget(
    records: &Collection<Document>,
    session: &mut ClientSession,
    policy: Option<BudgetPolicy>,
    now: impl FnOnce() -> u64,
    owner_key: impl FnOnce() -> String,
    decode: impl FnOnce(&Document) -> Result<OwnerBudget, BudgetError>,
) -> Result<Option<OwnerDailyBudget>, BudgetError> {
    let DailyReadPlan::Read(policy) = daily_read_plan(policy.as_ref()) else {
        return Ok(None);
    };
    let now = now();
    let ledger = records
        .find_one(doc! {"_id": owner_key()})
        .session(session)
        .await
        .map_err(|_| BudgetError::Unavailable)?
        .as_ref()
        .map(decode)
        .transpose()?;
    // Quota reads stay bounded to the exact owner ledger. Admission alone
    // initializes missing rows from cumulative Agent usage.
    owner_daily_budget_view(ledger, policy, now).map(Some)
}

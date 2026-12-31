//! Bootstrap a missing owner budget from retained cumulative model usage.

use cma_types::SubjectId;
use mongodb::bson::{doc, Document};
use mongodb::error::Error as MongoError;
use mongodb::{ClientSession, Collection};

use crate::budget::{BudgetError, BudgetPolicy, OwnerBudget};
use crate::budget_baseline_rules::{
    budget_baseline_next_row, budget_baseline_spend, BUDGET_BASELINE_MAX_ROWS,
};

pub enum BudgetBaselineError<E> {
    Budget(BudgetError),
    Decode(E),
    Driver(MongoError),
}

// formal: core — Check each actual cursor row against the bounded scan before decoding and valuing its retained usage. | budget_baseline_rules::budget_baseline_next_row
pub async fn recorded_owner_usage<E>(
    agents: &Collection<Document>,
    owner: &SubjectId,
    policy: &BudgetPolicy,
    now: u64,
    session: &mut ClientSession,
    mut decode_usage: impl FnMut(&Document) -> Result<Option<(u64, u64)>, E>,
) -> Result<OwnerBudget, BudgetBaselineError<E>> {
    use BudgetBaselineError::{Budget, Decode, Driver};

    let mut cursor = agents
        .find(doc! {"owner": owner.as_str()})
        .limit(i64::from(BUDGET_BASELINE_MAX_ROWS) + 1)
        .session(&mut *session)
        .await
        .map_err(Driver)?;
    let mut result = OwnerBudget {
        token_units: Some([policy.input_token_units, policy.output_token_units]),
        ..OwnerBudget::default()
    };
    result.advance(policy, now).map_err(Budget)?;
    let mut count = 0;
    while cursor.advance(&mut *session).await.map_err(Driver)? {
        count = budget_baseline_next_row(count).ok_or(Budget(BudgetError::Unavailable))?;
        let document = cursor.deserialize_current().map_err(Driver)?;
        let usage = decode_usage(&document).map_err(Decode)?;
        result.spent = budget_baseline_spend(policy, result.spent, usage).map_err(Budget)?;
    }
    Ok(result)
}

//! Evaluate a platform spend period and publish only committed entries.

use crate::budget::{BudgetError, Closure, Evaluation, PlatformBudgetPolicy, PlatformPeriodLedger};
use crate::budget_evaluation_rules::{
    budget_evaluation_after_fence, budget_evaluation_requires_write,
};

// formal: core — Evaluate the actual ledger and bind the external transaction and alert sink to the write decision and committed result. | budget_evaluation_rules::budget_evaluation_requires_write
pub async fn persist_budget_evaluation(
    policy: &PlatformBudgetPolicy,
    settings_revision: u64,
    mut ledger: PlatformPeriodLedger,
    now: u64,
    persist: impl AsyncFnOnce(u64, u64, PlatformPeriodLedger) -> Result<bool, BudgetError>,
    mut alert: impl FnMut(&Closure),
) -> Result<Option<Evaluation>, BudgetError> {
    let evaluated_at = ledger.evaluated_at;
    let expected_revision = ledger.revision;
    let evaluation = ledger.evaluate(policy, settings_revision, now)?;
    if !budget_evaluation_requires_write(&evaluation, evaluated_at, now) {
        return Ok(Some(evaluation));
    }
    let committed = persist(settings_revision, expected_revision, ledger).await?;
    let evaluation = budget_evaluation_after_fence(evaluation, committed);
    evaluation.entered.iter().for_each(&mut alert);
    Ok(Some(evaluation))
}

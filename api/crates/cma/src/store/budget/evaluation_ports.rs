//! Supply the original platform budget transaction and alert sink to Usage.
use super::*;
use cma_usage::budget_evaluation::persist_budget_evaluation;
use layer2_core::budget::PlatformBudgetPolicy;

impl MongoSandboxStore {
    // formal: core — Pass the original ledger and retained counter snapshot to the Usage evaluation and transition writer. | cma_usage::budget_evaluation_rules::budget_evaluation_requires_write
    pub(in crate::store::budget) async fn persist_evaluation(
        &self,
        platform: &PlatformBudgetPolicy,
        revision: u64,
        read: super::super::period_storage::PeriodState,
        now: u64,
    ) -> Result<Option<Evaluation>, BudgetError> {
        let super::super::period_storage::PeriodState { ledger, counters } = read;
        persist_budget_evaluation(
            platform,
            revision,
            ledger,
            now,
            async |settings_revision, expected, ledger| {
                let state = super::super::period_storage::PeriodState { ledger, counters };
                super::super::transitions::persist(
                    &self.budget_settings,
                    &self.model_budget,
                    settings_revision,
                    Some(expected),
                    &state,
                )
                .await
            },
            super::super::period::alert,
        )
        .await
    }
}

#[cfg(test)]
#[path = "evaluation_tests.rs"]
mod tests;

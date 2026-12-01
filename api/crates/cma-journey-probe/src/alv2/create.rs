//! Warm and cold creation qualification cases.

mod catalog;
mod identity;
mod replay;
mod runner;
mod settlement;
mod validate;

use super::evidence::Result;
use super::types::{CaseClass, CaseContext, CaseSpec, OperationResult, PlanCase};

pub use catalog::{CreationVariant, LatencyBounds};
pub use replay::validate_creation_replays;
pub use validate::validate_creation;

/// Independent SLA, fault, replay and live-model populations.
pub fn cases() -> Vec<CaseSpec> {
    let mut definitions: Vec<_> = CreationVariant::ALL
        .into_iter()
        .map(|variant| variant.spec(variant.class()))
        .collect();
    definitions.push(CreationVariant::WarmStandard.spec(CaseClass::Realism));
    definitions.push(CreationVariant::ColdStandard.spec(CaseClass::Realism));
    definitions
}

/// Consume the independently authenticated operator observation for this case.
/// U2 verifies the frozen fixture bundle and preserves original dispatch and receipts.
pub async fn run(case: &PlanCase, context: &CaseContext<'_>) -> Result<OperationResult> {
    let observed = context.observe()?;
    runner::complete_case(case, context, observed)
}

#[cfg(test)]
mod tests;

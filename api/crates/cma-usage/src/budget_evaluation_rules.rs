//! Persistence decisions for a platform spend evaluation.

use crate::budget::Evaluation;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("budget_evaluation_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
const REFRESH_SECONDS: u64 = 60;

#[cfg_attr(verus_keep_ghost, verus_spec(write =>
    ensures budget_evaluation_write_rule(evaluation, evaluated_at, now, write)
))]
pub fn budget_evaluation_requires_write(
    evaluation: &Evaluation,
    evaluated_at: u64,
    now: u64,
) -> bool {
    evaluation.changed() || now.saturating_sub(evaluated_at) >= REFRESH_SECONDS
}

#[cfg_attr(verus_keep_ghost, verus_spec(output =>
    ensures budget_evaluation_fence_rule(&evaluation, committed, &output)
))]
pub fn budget_evaluation_after_fence(evaluation: Evaluation, committed: bool) -> Evaluation {
    if committed {
        evaluation
    } else {
        Evaluation {
            entered: Vec::new(),
            lifted: Vec::new(),
        }
    }
}

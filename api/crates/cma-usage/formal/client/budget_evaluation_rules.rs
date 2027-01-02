use cma_usage::{budget::{Closure, ClosureReason, Evaluation}, budget_evaluation_rules::*};
use vstd::prelude::*;

verus! {
pub fn unchanged_budget_refreshes_at_sixty_seconds() {
    let unchanged = Evaluation { entered: Vec::new(), lifted: Vec::new() };
    let mut lift = Evaluation { entered: Vec::new(), lifted: Vec::new() };
    lift.lifted.push(ClosureReason::SpendStop);
    let early = budget_evaluation_requires_write(&unchanged, 100, 159);
    let at_deadline = budget_evaluation_requires_write(&unchanged, 100, 160);
    let rollback = budget_evaluation_requires_write(&unchanged, 100, 99);
    let changed = budget_evaluation_requires_write(&lift, 100, 99);
    assert(!early && at_deadline && !rollback && changed); // checks budget_evaluation_write_rule as budget_evaluation_requires_write with budget_evaluation_rules::unchanged_budget_refreshes_at_sixty_seconds in budget_evaluation_boundary::evaluation_writes_for_a_change_or_at_the_exact_refresh
}

pub fn a_lost_budget_fence_discards_the_actual_evaluation() {
    let mut evaluation = Evaluation { entered: Vec::new(), lifted: Vec::new() };
    evaluation.entered.push(Closure { reason: ClosureReason::SpendStop, since: 120, settings_revision: 3, committed_at_entry: 19 });
    evaluation.lifted.push(ClosureReason::MeteringUnavailable);
    let mut draft = Evaluation { entered: Vec::new(), lifted: Vec::new() };
    draft.entered.push(Closure { reason: ClosureReason::SpendStop, since: 120, settings_revision: 3, committed_at_entry: 19 });
    draft.lifted.push(ClosureReason::MeteringUnavailable);
    let written = budget_evaluation_after_fence(evaluation, true);
    let lost = budget_evaluation_after_fence(draft, false);
    let ghost retained = written.entered@.len() == 1 && written.entered@[0].committed_at_entry == 19
        && written.lifted@ =~= seq![ClosureReason::MeteringUnavailable];
    assert(retained && lost.entered@.len() == 0 && lost.lifted@.len() == 0); // checks budget_evaluation_fence_rule as budget_evaluation_after_fence with budget_evaluation_rules::a_lost_budget_fence_discards_the_actual_evaluation in budget_evaluation_boundary::a_stale_evaluation_returns_no_entries_or_lifts
}

}

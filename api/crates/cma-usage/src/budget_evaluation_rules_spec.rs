verus! {

pub open spec fn budget_evaluation_write_rule(
    evaluation: &Evaluation, evaluated_at: u64, now: u64, write: bool,
) -> bool {
    let age = if now >= evaluated_at { now as int - evaluated_at as int } else { 0 };
    write == (evaluation.entered@.len() > 0 || evaluation.lifted@.len() > 0 || age >= 60)
}

pub open spec fn budget_evaluation_fence_rule(
    evaluation: &Evaluation, committed: bool, output: &Evaluation,
) -> bool {
    if committed {
        output.entered@ == evaluation.entered@ && output.lifted@ == evaluation.lifted@
    } else {
        output.entered@.len() == 0 && output.lifted@.len() == 0
    }
}

}

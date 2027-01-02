verus! {

pub open spec fn observed_stage_label_rule(stage: Option<Stage>, label: &str) -> bool {
    &&& stage.is_none() <==> label@ == "none"@
    &&& stage matches Some(observed) ==> stage_label(observed, label)
}
pub open spec fn stage_label(stage: Stage, result: &str) -> bool {
    &&& (stage is Inventory) <==> result@ == "inventory"@
    &&& (stage is Allocation) <==> result@ == "allocation"@
    &&& (stage is Measured) <==> result@ == "measured"@
    &&& (stage is Source) <==> result@ == "source"@
    &&& (stage is Write) <==> result@ == "write"@
    &&& (stage is Authority) <==> result@ == "authority"@
}

pub open spec fn stage_slot(stage: Stage, result: usize) -> bool {
    &&& result < 6
    &&& (stage is Inventory) <==> result == 0
    &&& (stage is Allocation) <==> result == 1
    &&& (stage is Measured) <==> result == 2
    &&& (stage is Source) <==> result == 3
    &&& (stage is Write) <==> result == 4
    &&& (stage is Authority) <==> result == 5
}

pub open spec fn outcome_label(outcome: Outcome, result: &str) -> bool {
    &&& (outcome is Cancelled) <==> result@ == "cancelled"@
    &&& (outcome is Failed) <==> result@ == "failed"@
    &&& (outcome is Complete) <==> result@ == "complete"@
}

pub open spec fn report_trace_new_rule(result: Progress) -> bool {
    result.failed_stage is None && result.outcome is Cancelled
}

pub open spec fn report_trace_observe_rule(
    before: &Progress, after: &Progress, stage: Stage, accepted: bool,
) -> bool {
    &&& accepted ==> after.failed_stage == before.failed_stage && after.outcome == before.outcome
    &&& !accepted ==> after.failed_stage == Some(stage) && after.outcome is Failed
}

pub open spec fn report_trace_finish_rule(
    before: &Progress, after: &Progress, succeeded: bool,
) -> bool {
    &&& after.failed_stage == before.failed_stage
    &&& (after.outcome is Complete) <==> succeeded
    &&& (after.outcome is Failed) <==> !succeeded
}
}

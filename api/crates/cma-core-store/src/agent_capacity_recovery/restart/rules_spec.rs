verus! {

pub open spec fn recovery_retained_step_rule<T>(stored: Option<T>, phase: Option<ResultPhase>, step: RetainedStep<T>) -> bool {
    match step {
        RetainedStep::Prove(value) => stored == Some(value) && phase == Some(ResultPhase::Completed),
        RetainedStep::Next => stored is Some && phase is Some && phase != Some(ResultPhase::Completed),
        RetainedStep::Wait => stored is None || phase is None,
    }
}

} // verus!

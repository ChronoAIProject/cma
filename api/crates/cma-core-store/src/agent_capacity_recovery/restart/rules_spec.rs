verus! {

pub open spec fn recovery_retained_step_rule<T>(stored: Option<T>, phase: Option<ResultPhase>, step: RetainedStep<T>) -> bool {
    match step {
        RetainedStep::Prove(value) => stored == Some(value) && phase == Some(ResultPhase::Completed),
        RetainedStep::Next => stored is Some && phase is Some && phase != Some(ResultPhase::Completed),
        RetainedStep::Wait => stored is None || phase is None,
    }
}


pub open spec fn recovery_publication_predicate(agent: &str, incarnation: &str, stored_agent: Option<&str>, stored_incarnation: Option<&str>, key: Option<&[u8]>, prefix: &[u8], matching: bool) -> bool {
    matching <==> {
        &&& stored_agent matches Some(a) && a@ == agent@
        &&& stored_incarnation matches Some(c) && c@ == incarnation@
        &&& match key {
            Some(k) => k@.len() >= prefix@.len()
                && (forall |i: int| 0 <= i < prefix@.len() ==> #[trigger] k@[i] == prefix@[i]),
            None => false,
        }
    }
}

} // verus!

verus! {

pub open spec fn publication_source_rule(format: PointFormat, segmented: bool) -> bool {
    segmented == (format is Segmented)
}

pub open spec fn publication_witness_step_rule(newest: Option<i64>, observed: i64, step: WitnessStep) -> bool {
    match step {
        WitnessStep::Newest => newest is None,
        WitnessStep::Older => newest matches Some(newest) && observed < newest,
        WitnessStep::Refuse => newest matches Some(newest) && observed >= newest,
    }
}

#[verifier::prophetic]
pub open spec fn publication_proof_current_answers_once<'a, A, F: Fn(&'a A, &'a A) -> bool>(
    database: (&str, &str), agents: (&'a A, &'a A), equal: F,
) -> bool {
    database.0@ == database.1@ ==> crate::rules::answers_one_result_for(equal, agents.0, agents.1)
}

#[verifier::prophetic]
pub open spec fn publication_proof_current_rule<'a, A, F: Fn(&'a A, &'a A) -> bool>(
    database: (&str, &str), agents: (&'a A, &'a A), equal: F, current: bool,
) -> bool {
    if current {
        database.0@ == database.1@ && equal.ensures(agents, true)
    } else {
        database.0@ == database.1@ ==> equal.ensures(agents, false)
    }
}

pub open spec fn publication_witness_row_rule(seen: u8, bytes: usize, limit: usize, admitted: bool) -> bool {
    admitted <==> seen <= 2 && bytes <= limit
}

}

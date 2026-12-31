verus! {

pub open spec fn agent_roster_parent_rule(parent: Confirmed<()>, admits: bool) -> bool {
    admits <==> parent is Applied
}

pub open spec fn agent_roster_refusal_rule<D, E>(error: AdmissionError<D, E>, duplicate: D, refusal: Result<D, E>) -> bool {
    match error {
        AdmissionError::Domain(error) => refusal == Ok::<D, E>(error),
        AdmissionError::AgentDuplicate => refusal == Ok::<D, E>(duplicate),
        AdmissionError::Driver(error) => refusal == Err::<D, E>(error),
    }
}

}

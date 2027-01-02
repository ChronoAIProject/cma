verus! {

pub open spec fn admission_error_rule<D, E>(error: StepError<D, E>, result: AdmissionError<D, E>) -> bool {
    match result {
        AdmissionError::Domain(kept) => error == StepError::<D, E>::Domain(kept),
        AdmissionError::Driver(kept) => error == StepError::<D, E>::Driver(kept),
        AdmissionError::AgentDuplicate => false,
    }
}

#[verifier::prophetic]
pub open spec fn step_error_rule<D, E, F: FnOnce(E) -> D>(
    error: StepError<D, E>, convert: F, result: ReportedError<D>,
) -> bool {
    match error {
        StepError::Domain(kept) => !result.converted && result.error == kept,
        StepError::Driver(source) => result.converted && convert.ensures((source,), result.error),
    }
}

}

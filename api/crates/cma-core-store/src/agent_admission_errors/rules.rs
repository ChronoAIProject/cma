//! Keep a transactional error in its category with its exact payload.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// An error of one helper step, either of the domain or of the driver.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum StepError<D, E> {
    Domain(D),
    Driver(E),
}

/// An error of one admission transaction.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug)]
pub enum AdmissionError<D, E> {
    Domain(D),
    Driver(E),
    AgentDuplicate,
}

/// The error a caller reports, and whether the driver conversion produced it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReportedError<D> {
    pub error: D,
    pub converted: bool,
}

// Rule — A step error keeps its category and payload as an admission error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admission_error_rule(error, result)))]
pub fn admission_error<D, E>(error: StepError<D, E>) -> AdmissionError<D, E> {
    match error {
        StepError::Domain(error) => AdmissionError::Domain(error),
        StepError::Driver(error) => AdmissionError::Driver(error),
    }
}

// Rule — A domain error is returned unchanged; only a driver error is converted, once, from its own payload.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires error matches StepError::Driver(source) ==> crate::rules::answers_one_result_to(convert, source),
    ensures step_error_rule(error, convert, result),
))]
pub fn step_error<D, E, F: FnOnce(E) -> D>(error: StepError<D, E>, convert: F) -> ReportedError<D> {
    match error {
        StepError::Domain(error) => ReportedError {
            error,
            converted: false,
        },
        StepError::Driver(error) => ReportedError {
            error: convert(error),
            converted: true,
        },
    }
}

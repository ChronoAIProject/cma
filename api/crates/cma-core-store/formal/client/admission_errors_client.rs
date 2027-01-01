use cma_core_store::agent_admission_errors::rules::*;
use vstd::prelude::*;

verus! {

fn an_admission_error_keeps_its_category_and_payload() {
    let domain = admission_error::<u64, u32>(StepError::Domain(7));
    let driver = admission_error::<u64, u32>(StepError::Driver(9));
    assert(domain == AdmissionError::<u64, u32>::Domain(7) && driver == AdmissionError::<u64, u32>::Driver(9)); // checks admission_error_rule with admission_errors_client::an_admission_error_keeps_its_category_and_payload in agent_admission_errors::admission_errors_preserve_original_category_and_payload
}

fn converted(source: u32) -> (result: u64)
    ensures result == source + 100,
{
    source as u64 + 100
}

fn only_a_driver_error_is_converted() {
    let domain = step_error(StepError::<u64, u32>::Domain(7), converted);
    let driver = step_error(StepError::<u64, u32>::Driver(9), converted);
    assert(domain.error == 7 && !domain.converted && driver.error == 109 && driver.converted); // checks step_error_rule with admission_errors_client::only_a_driver_error_is_converted in agent_admission_errors::admission_helper_errors_keep_original_category_and_converter
}

proof fn a_converted_error_has_one_answer<D, E, F: FnOnce(E) -> D>(
    error: StepError<D, E>, convert: F, one: ReportedError<D>, other: ReportedError<D>,
)
    requires
        error matches StepError::Driver(source) ==> cma_core_store::rules::answers_one_result_to(convert, source),
        step_error_rule(error, convert, one),
        step_error_rule(error, convert, other),
    ensures one == other,
{
}

}

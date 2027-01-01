use cma_usage::operator_ceilings_rules::*;
use vstd::prelude::*;

verus! {

fn check_operator_ceilings_field() {
    let absent = operator_ceilings_field::<u64>(None);
    let malformed = operator_ceilings_field::<u64>(Some(Err(())));
    let supplied = operator_ceilings_field(Some(Ok(47u64)));
    assert(malformed is Malformed); // checks operator_ceilings_field_rule as operator_ceilings_field with check_operator_ceilings_field in operator_ceilings::absent_policy_and_malformed_policy_have_distinct_results
    assert(absent is Default);
    assert(supplied == CeilingsField::Decode(47));
}

fn check_operator_ceilings_write() {
    let unchanged = operator_ceilings_write::<u64>(None, true, 7);
    let insert = operator_ceilings_write(Some(5u64), false, 0);
    let initial = operator_ceilings_write(Some(6u64), true, 0);
    let existing = operator_ceilings_write(Some(8u64), true, 7);
    assert(initial matches CeilingsWrite::Update {next, fence} && next == 6 && fence is SetInitial); // checks operator_ceilings_write_rule as operator_ceilings_write with check_operator_ceilings_write in operator_ceilings::singleton_write_uses_the_original_revision_and_selected_record
    assert(unchanged is Unchanged);
    assert(insert matches CeilingsWrite::Update {next, fence} && next == 5 && fence is Insert);
    assert(existing matches CeilingsWrite::Update {next, fence} && next == 8 && fence == CeilingsFence::SetRevision(7));
}

fn check_operator_ceilings_evidence() {
    let missing = operator_ceilings_evidence::<u64>(None);
    let evidence = operator_ceilings_evidence(Some(39u64));
    assert(evidence == Ok(39)); // checks operator_ceilings_evidence_rule as operator_ceilings_evidence with check_operator_ceilings_evidence in operator_ceilings::history_requires_the_actual_change_record
    assert(missing == Err(()));
}

fn check_operator_ceilings_failure() {
    let domain = operator_ceilings_failure::<u64, u64>(CeilingsFailure::Domain(64));
    let driver = operator_ceilings_failure::<u64, u64>(CeilingsFailure::Driver { error: 19, retry: false });
    let retry = operator_ceilings_failure::<u64, u64>(CeilingsFailure::Driver { error: 18, retry: true });
    assert(domain == CeilingsFailureAction::Domain(64)); // checks operator_ceilings_failure_rule as operator_ceilings_failure with check_operator_ceilings_failure in operator_ceilings::domain_failure_survives_and_only_selected_driver_errors_retry
    assert(driver == CeilingsFailureAction::Driver(19));
    assert(retry is Retry);
}

}

use cma_operation_runner::agent_ownership::owner_observation::{remaining_lease_ms, renewal_text};

verus! {

pub fn check_remaining_lease(millis: i64) {
    let ending = remaining_lease_ms(Some(0));
    assert(ending is Some); // checks remaining_lease_result with check_remaining_lease in owner_observation::only_a_present_lease_time_that_is_not_negative_is_reported
    let past = remaining_lease_ms(Some(-1));
    let absent = remaining_lease_ms(None);
    assert(past is None && absent is None);
    let exact = remaining_lease_ms(Some(millis));
    assert(exact matches Some(left) ==> left as int == millis as int);
}

pub fn check_renewal_text(owners: usize) {
    let single = renewal_text(None);
    let batch = renewal_text(Some(owners));
    assert(single.names_one_owner && !batch.names_one_owner); // checks renewal_text_result with check_renewal_text in owner_observation::renewal_records_name_the_driver_failure_without_its_message
    assert(single.operation@ == "renew"@ && batch.operation@ == "renew_batch"@);
}

}

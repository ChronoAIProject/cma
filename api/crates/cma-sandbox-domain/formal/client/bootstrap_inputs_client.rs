use cma_sandbox_domain::bootstrap_inputs::*;
use vstd::prelude::*;

verus! {

pub fn check_provisioning_execution_valid() {
    let exact = provisioning_execution_valid(600, 1_800, 1_000);
    let outside = provisioning_execution_valid(601, 1_800, 1_000);
    let before = provisioning_execution_valid(600, 599, 1_000);
    assert(exact && !outside && !before); // checks provisioning_execution_valid_result with bootstrap_inputs_client::check_provisioning_execution_valid in bootstrap_inputs_cases::bootstrap_inputs_obey_original_bounds_and_release
}

pub fn check_home_attachment_receipt() {
    let released = home_attachment_receipt(true, Some(17u64));
    let exact = home_attachment_receipt(false, Some(17u64));
    assert(released is None && exact == Some(17u64)); // checks home_attachment_receipt_result with bootstrap_inputs_client::check_home_attachment_receipt in bootstrap_inputs_cases::bootstrap_inputs_obey_original_bounds_and_release
}

}

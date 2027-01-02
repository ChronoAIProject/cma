use cma_operation_runner::fenced_timeout::provision_bootstrap_inputs::*;
use vstd::prelude::*;

verus! {

pub fn check_provision_bootstrap_home() {
    let entered = provision_bootstrap_home::<u64,u64,u64,u64,u64>(BootstrapHomeObservation::Home(Some(17)));
    let refused = provision_bootstrap_home::<u64,u64,u64,u64,u64>(BootstrapHomeObservation::Validated(17, Err(19)));
    let invalid_target = provision_bootstrap_home::<u64,u64,u64,u64,u64>(BootstrapHomeObservation::Target(21, Err(23)));
    assert(entered == BootstrapHomeAction::Validate(17u64) && refused is InvalidAuthority && invalid_target == BootstrapHomeAction::Refuse(23u64)); // checks provision_bootstrap_home_result with provision_bootstrap_inputs_client::check_provision_bootstrap_home in fenced_timeout::provision_bootstrap_inputs::bootstrap_inputs_keep_original_payloads_and_refusals
}

pub fn check_provision_bootstrap_execution() {
    let exact = provision_bootstrap_execution(Some((600,1800,1000)));
    let refused = provision_bootstrap_execution(Some((600,599,1000)));
    assert(exact == Some((600u64,1800u64,1000u32)) && refused is None); // checks provision_bootstrap_execution_result with provision_bootstrap_inputs_client::check_provision_bootstrap_execution in fenced_timeout::provision_bootstrap_inputs::bootstrap_inputs_keep_original_payloads_and_refusals
}

pub fn check_provision_bootstrap_clock() {
    let exact = provision_bootstrap_clock::<u8>(Ok(17));
    let pre_epoch = provision_bootstrap_clock(Err(19u8));
    assert(exact == 17 && pre_epoch == 0); // checks provision_bootstrap_clock_result with provision_bootstrap_inputs_client::check_provision_bootstrap_clock in fenced_timeout::provision_bootstrap_inputs::bootstrap_inputs_keep_original_payloads_and_refusals
}

pub fn check_provision_bootstrap_fingerprint() {
    let exact = provision_bootstrap_fingerprint::<u64,u8>(Ok(17));
    let failed = provision_bootstrap_fingerprint::<u64,u8>(Err(19));
    assert(exact == Some(17u64) && failed is None); // checks provision_bootstrap_fingerprint_result with provision_bootstrap_inputs_client::check_provision_bootstrap_fingerprint in fenced_timeout::provision_bootstrap_inputs::bootstrap_inputs_keep_original_payloads_and_refusals
}

}

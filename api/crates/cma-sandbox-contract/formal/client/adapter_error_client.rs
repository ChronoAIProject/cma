use cma_sandbox_contract::error::AdapterError;
use vstd::prelude::*;

verus! {

pub fn check_native_pool_binding_hold() {
    let absent = AdapterError::NativePoolDefinitionAbsent { pool: false, template: true };
    let held = absent.is_native_pool_binding_hold();
    assert(held); // checks native_pool_binding_hold_rule with adapter_error_client::check_native_pool_binding_hold in boundary::errors::adapter_failure_classifications_use_exact_error_variants_and_text
    let drift = AdapterError::NativePoolConfigurationDrift.is_native_pool_binding_hold();
    assert(drift);
    let uid = AdapterError::NativePoolBindingUidMismatch.is_native_pool_binding_hold();
    assert(!uid);
}

pub fn check_native_home_identity_refusal() {
    let exact = "native home identity changed or disappeared".to_owned();
    let refused = AdapterError::Rejected(exact).is_native_home_identity_refusal();
    assert(refused); // checks native_home_identity_refusal_rule with adapter_error_client::check_native_home_identity_refusal in boundary::errors::adapter_failure_classifications_use_exact_error_variants_and_text
    let exact = "native home identity changed or disappeared".to_owned();
    let unavailable = AdapterError::Unavailable(exact).is_native_home_identity_refusal();
    assert(!unavailable);
    let similar = "native home identity changed or disappeared ".to_owned();
    let other = AdapterError::Rejected(similar).is_native_home_identity_refusal();
    assert(!other);
}

pub fn check_adapter_runtime_loss() {
    let detail = "synthetic runtime unavailable".to_owned();
    let lost = AdapterError::Unavailable(detail).is_runtime_loss();
    assert(lost); // checks adapter_runtime_loss_rule with adapter_error_client::check_adapter_runtime_loss in boundary::errors::adapter_failure_classifications_use_exact_error_variants_and_text
    let detail = "synthetic runtime unavailable".to_owned();
    let rejected = AdapterError::Rejected(detail).is_runtime_loss();
    assert(!rejected);
}

}

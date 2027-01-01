use cma_runtime_wire::runtime_failure::WireValueError;
use cma_sandbox_contract::error::{from_wire_value, AdapterError, ContextApplication, ContextCategory};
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

pub fn check_adapter_error_context() {
    let original = "original".to_owned();
    let selected = AdapterError::AtCapacity(original).context_application();
    let ghost exact = (&selected) matches ContextApplication::Format(category, text)
        && *category == ContextCategory::AtCapacity && text@ == "original"@;
    assert(exact); // checks adapter_error_context_rule with adapter_error_client::check_adapter_error_context in boundary::errors::adapter_failure_classifications_use_exact_error_variants_and_text
    let untouched = AdapterError::AccessRevoked.context_application();
    assert((&untouched) matches ContextApplication::Unchanged(error) && error is AccessRevoked);
}

pub fn check_adapter_context_message() {
    let detail = "synthetic detail".to_owned();
    let contextualized = ContextCategory::Rejected.with_message(detail);
    let ghost preserved = (&contextualized) matches AdapterError::Rejected(message)
        && message@ == "synthetic detail"@;
    assert(preserved); // checks adapter_context_message_rule with adapter_error_client::check_adapter_context_message in boundary::errors::adapter_failure_classifications_use_exact_error_variants_and_text
    let detail = "unavailable".to_owned();
    let contextualized = ContextCategory::Unavailable.with_message(detail);
    assert((&contextualized) matches AdapterError::Unavailable(message) && message@ == "unavailable"@);
}

pub fn check_wire_value_error_conversion() {
    let detail = "typed Wire rejection".to_owned();
    let error = from_wire_value(WireValueError::Rejected(detail));
    let ghost exact = (&error) matches AdapterError::Rejected(message) && message@ == "typed Wire rejection"@;
    assert(exact); // checks wire_value_error_conversion_rule with adapter_error_client::check_wire_value_error_conversion in boundary::errors::adapter_failure_classifications_use_exact_error_variants_and_text
    let detail = "typed Wire unavailable".to_owned();
    let unavailable = from_wire_value(WireValueError::Unavailable(detail));
    assert((&unavailable) matches AdapterError::Unavailable(message) && message@ == "typed Wire unavailable"@);
}

}

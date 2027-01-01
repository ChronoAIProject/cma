verus! {

pub use crate::error::stale_fence::{decoded_fence_unique, stale_fence_conflict_rule};

pub use super::error::adapter_error::{
    adapter_context_message_rule, adapter_error_context_rule, adapter_runtime_loss_rule,
    native_home_identity_refusal_rule, native_pool_binding_hold_rule, wire_value_error_conversion_rule,
};

pub open spec fn startup_failure_label(class: RuntimeStartupFailureClass, label: &str) -> bool {
    &&& (class is ExitedBeforeServing) == (label@ == "exited_before_serving"@)
    &&& (class is OutOfMemory) == (label@ == "out_of_memory"@)
    &&& (class is Terminated) == (label@ == "terminated"@)
}

}

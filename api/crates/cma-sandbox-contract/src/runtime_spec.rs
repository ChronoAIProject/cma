pub use state::{is_running as check_running_state, runtime_state_is_running};

pub use image_labels::pool_image_label_rule;

verus! {
pub open spec fn runtime_lifecycle_running_rule(value: &RuntimeLifecycle, result: bool) -> bool {
    result == runtime_state_is_running(vstd::utf8::encode_utf8(value.state@))
}
}

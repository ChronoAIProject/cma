mod authority;
mod binding_policy;
mod claimed_service;
mod projection;

pub use authority::{TriggerExecutionAuthorization, TriggerExecutionFence, TriggerExecutionProof};
pub use binding_policy::{is_bound_trigger_first, TriggerFirstMessagePolicy};
pub use cma_sandbox_domain::trigger_first_message_binding::TriggerFirstMessageBinding;
pub(in crate::sandbox) use projection::{fence_first, project_delivery};
pub(in crate::sandbox) use binding_policy::prepare_trigger;

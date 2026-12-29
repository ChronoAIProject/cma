//! Provider-specific policy for the control plane's native sandbox adapter.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

mod claim_member;
mod fenced_delete;
mod kube_request_fields;
pub mod kube_requests;
mod native_ownership;
mod native_retry;
mod pool_trace;
mod retiring_pod;
mod retiring_stop;
mod retry;
mod scheduling;

pub use claim_member::{claim_member_owned, ClaimMemberIdentity};
pub use fenced_delete::{fenced_delete_params, DeleteFenceRefusal};
pub use native_ownership::{
    aborted_claim_matches, different_claim_controller, verify_retirement_definition,
    ObservedRetirementDefinition, RetirementDefinition, RetirementDefinitionRefusal,
};
pub use native_retry::{native_retry_layer, NativeRetry, SingleCreateDispatch};
pub use pool_trace::{PoolCreateReply, PoolReconcileTrace, PoolWriteDecision, ProviderWrite};
pub use retiring_pod::NativeOwnerReference as RetiringPodOwner;
pub use retiring_pod::{
    retiring_pod_matches, retiring_stop_advances, NativeOwnerReference, RETIRING_POD_GRACE_SECONDS,
};
pub use retiring_stop::retiring_pod_delete_params;
pub use retry::{native_pool_write, NATIVE_POOL_API_VERSION};
pub use scheduling::classes as scheduling_classes;

#[cfg(verus_keep_ghost)]
include!("lib_spec.rs");

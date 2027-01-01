//! Provider-specific policy for the control plane's native sandbox adapter.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

#[path = "native_ownership/cleanup_member.rs"]
mod cleanup_member;
mod create;
#[path = "native_ownership/direct_pod.rs"]
mod direct_pod;
#[path = "native_ownership/inventory_gate.rs"]
mod inventory_gate;
pub mod receiver_renewal;
pub mod released_runtime;
mod retry;
mod scheduling;

pub use cleanup_member::{
    cleanup_member_action, cleanup_member_owned, CleanupMemberAction, NativeOwnerReference,
    ObservedCleanupMember,
};
pub use create::{
    allocation_create_action, create_disposition, AllocationCreateAction, CreateDisposition,
    CreateEvidence, CreatePolicy,
};
pub use direct_pod::{
    direct_pod_absence_version, direct_pod_disposition, DirectPodDisposition,
    DIRECT_POD_ABSENCE_FALLBACK,
};
pub use inventory_gate::{
    inventory_claim_record, inventory_identity_count_allowed, inventory_page_progress,
    inventory_page_token, inventory_page_version, InventoryClaimRecord, InventoryPageRefusal,
};
pub use retry::{native_pool_write, NATIVE_POOL_API_VERSION};
pub use scheduling::classes as scheduling_classes;

#[cfg(verus_keep_ghost)]
include!("lib_spec.rs");

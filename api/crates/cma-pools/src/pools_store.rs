//! MongoDB operations on the records that belong to warm pools.
//!
//! The store opens no transaction. Each step borrows the caller's session, so the caller's own
//! records and the pool records commit or abort together.

use mongodb::Database;

pub(crate) mod admin_inventory;
pub(crate) mod admin_receipt;
pub(crate) mod admin_receipt_policy;
mod agent_lifecycle_operations;
pub(crate) mod candidate_drain;
mod claim_cleanup;
pub(crate) mod cold_target;
pub(crate) mod claim_lease;
pub(crate) mod claim_lease_policy;
pub(crate) mod lane_bootstrap;
pub(crate) mod lane_bootstrap_policy;
pub(crate) mod lane_release_bson;
pub(crate) mod lane_release_bson_policy;
pub(crate) mod lane_retarget;
pub(crate) mod lane_retarget_policy;
pub(crate) mod lease_ops;
pub(crate) mod mutation_permit_policy;
pub(crate) mod mutation_permits;
mod native_queries;
pub(crate) mod native_reads;
mod native_v2;
pub(crate) mod op_lease_bson;
pub(crate) mod op_lease_policy;
pub(crate) mod operator_lane;
mod pool_bson_fields;
pub(crate) mod pool_bson_fields_policy;
pub(crate) mod sandbox_maintenance;
pub(crate) mod selected_lane;
pub(crate) mod selected_lane_policy;
pub(crate) mod target_bson;
pub(crate) mod target_bson_policy;
pub(crate) mod writable_shape_queries;

pub use agent_lifecycle_operations::canary_admission::policy::{
    configure_canary_policy, fence_canary_policy, read_canary_grant_slot, replace_canary_grant_slot,
    CanaryGrantSlot, CanaryLane, CanaryPolicyAuthority, CanaryPolicyKind, CanaryPolicyStoreError,
    CanarySlotReadError, CanarySlotWriteError,
};
pub use claim_cleanup::PoolClaimDetachError;
pub use native_v2::prepared_plan::{prepared_slot_target_capacity, PreparedTargetSnapshot};

/// Pool collections of one MongoDB database, opened with majority concerns.
#[derive(Clone)]
pub struct PoolsStore {
    database: Database,
}

impl PoolsStore {
    /// Use the database of the client whose sessions reach the steps of this store.
    // formal: no decision — Keep the supplied database handle.
    pub fn new(database: Database) -> Self {
        Self { database }
    }
}

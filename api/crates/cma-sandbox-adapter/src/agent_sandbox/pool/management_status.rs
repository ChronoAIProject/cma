//! Read native pool replica counts from the Kubernetes object.

use kube::api::DynamicObject;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::management_selection::pool_selection_matches;
use super::management_status_policy::{native_pool_ready_value, native_pool_target_value};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativePoolStatus<Binding> {
    pub binding: Binding,
    pub desired_replicas: u32,
    /// Zero until the controller reports the current pool generation.
    pub ready_replicas: u32,
    pub observed: bool,
}

impl<Binding> NativePoolStatus<Binding> {
    // formal: core — Check only the original readiness fields of this already selected binding. | agent_sandbox::pool::management_selection::pool_selection_matches
    pub fn has_ready_spare(&self) -> bool {
        pool_selection_matches(
            (true, true),
            (self.observed, self.desired_replicas, self.ready_replicas),
        )
    }
}

// formal: blocked — Read the original desired replicas from the pool. | serde_json field lookup and unsigned number decoding | Preserve the exact target limit and refuse missing or malformed values. | pool_management_status::pool_target_reads_only_a_bounded_unsigned_replica_count
pub fn native_pool_target(pool: &DynamicObject) -> Option<u32> {
    native_pool_target_value(pool.data["spec"]["replicas"].as_u64())
}

// formal: blocked — Read readiness for the original pool generation. | serde_json field lookup and signed and unsigned number decoding | Distinguish missing readyReplicas from a present malformed value. | pool_management_status::pool_ready_ignores_stale_generation_and_refuses_invalid_fresh_counts
pub fn native_pool_ready(pool: &DynamicObject) -> (bool, Option<u32>) {
    let status = &pool.data["status"];
    native_pool_ready_value(
        pool.metadata.generation,
        status["observedGeneration"].as_i64(),
        status.get("readyReplicas").map(Value::as_u64),
    )
}

//! Read native pool replica counts from the Kubernetes object.

use kube::api::DynamicObject;
use serde_json::Value;

use super::management_status_policy::{native_pool_ready_value, native_pool_target_value};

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

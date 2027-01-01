//! Read and verify the legacy snapshot used by a native pool.

use kube::{api::DynamicObject, Api, ResourceExt};

use super::management_target_policy::pool_seed_matches;

#[derive(Debug)]
pub enum PoolSeedError {
    Provider(kube::Error),
    Identity,
}

// formal: blocked — Accept the original live, ready seed snapshot. | Kubernetes GET, annotations and JSON status | Read the named snapshot once and preserve its provider error or identity refusal. | pool_management_target::seed_rule_requires_original_live_ready_snapshot
pub async fn verify_pool_seed(
    seeds: &Api<DynamicObject>,
    name: &str,
    uid: &str,
) -> Result<(), PoolSeedError> {
    let seed = seeds.get(name).await.map_err(PoolSeedError::Provider)?;
    if !pool_seed_matches(
        uid,
        seed.metadata.uid.as_deref(),
        seed.metadata.deletion_timestamp.is_some(),
        seed.annotations()
            .get("cma/home-seed-format")
            .map(String::as_str),
        seed.data["status"]["readyToUse"].as_bool(),
    ) {
        return Err(PoolSeedError::Identity);
    }
    Ok(())
}

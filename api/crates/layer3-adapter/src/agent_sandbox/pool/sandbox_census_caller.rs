//! Layer 3 bindings for the complete native Sandbox census.

use std::collections::BTreeSet;

use cma_sandbox_adapter::native_sandbox_census::{self, CensusClaim, CensusError, CensusResources};

use super::{
    claim_inventory, cleanup_inventory::cleanup_error, unavailable, AgentSandboxPools,
    NativePoolHomeOrigin, Result,
};

impl AgentSandboxPools {
    /// Complete native resource identities attributable to the scoped Sandboxes.
    // formal: blocked — Supply the original Claim and typed Home evidence to the native census. | Layer 3 receipt verification and Serde | Carry exact names and UIDs, validate the original origin only when asked, and preserve each refusal. | sandbox_census::tests::unreadable_or_invalid_home_origin_blocks_each_kind_until_attributed
    pub async fn sandbox_census(&self, sandbox_ids: &BTreeSet<String>) -> Result<Vec<String>> {
        native_sandbox_census::sandbox_census(
            CensusResources {
                claims: &self.claims,
                members: &self.members,
                pods: &self.pods,
                volumes: &self.volumes,
            },
            sandbox_ids,
            |raw_claim| {
                claim_inventory::parse_claim(&self.config, raw_claim).map(|claim| {
                    claim.map(|claim| CensusClaim {
                        name: claim.name,
                        uid: claim.uid,
                        sandbox_id: claim.request.home.sandbox_id,
                    })
                })
            },
            |encoded| {
                let origin: NativePoolHomeOrigin = serde_json::from_str(encoded).map_err(|_| {
                    unavailable("native Home origin is unreadable and cannot be attributed")
                })?;
                origin
                    .validate_for(
                        &self.config.namespace,
                        &self.config.deployment,
                        &origin.claim.request.home,
                    )
                    .map_err(|_| {
                        unavailable("native Home origin is invalid and cannot be attributed")
                    })?;
                Ok(origin.claim.request.home.sandbox_id)
            },
        )
        .await
        .map_err(|error| match error {
            CensusError::Inventory(error) => cleanup_error(error),
            CensusError::Authority(error) => error,
        })
    }
}

#[cfg(test)]
#[path = "sandbox_census_tests.rs"]
mod tests;

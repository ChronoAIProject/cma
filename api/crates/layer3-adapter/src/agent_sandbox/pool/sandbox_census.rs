//! Every native resource still attributed to a set of CMA Sandboxes, of any
//! kind and generation. Each kind is listed completely; a partial listing is
//! an error, never a smaller census. A Pod or PVC whose owning member Sandbox
//! is gone cannot be attributed to any Sandbox, so it is an error too: the
//! census proves absence only when every child still has a known parent.
use std::collections::BTreeSet;

use kube::ResourceExt;

use super::{
    association::owners, claim_inventory, cleanup_inventory::complete, unavailable,
    AgentSandboxPools, NativePoolHomeOrigin, Result, NATIVE_HOME_ANNOTATION,
};

/// The annotation an assigned member Sandbox carries for the CMA Sandbox.
const SANDBOX_ANNOTATION: &str = "cma/sandbox";
/// The API group version of member Sandboxes as their children reference them.
const SANDBOX_API: &str = "agents.x-k8s.io/v1beta1";

impl AgentSandboxPools {
    /// Claims whose recorded Home names a scoped Sandbox; member Sandboxes they
    /// own or that carry a scoped Sandbox or native Home origin annotation; Pods those members own
    /// or that carry the annotation; and PVCs those members own, carrying the
    /// annotation, or named for a scoped member's Home.
    pub async fn sandbox_census(&self, sandbox_ids: &BTreeSet<String>) -> Result<Vec<String>> {
        // The assigned Sandbox annotation, or a recorded native Home origin.
        let scoped = |annotations: &std::collections::BTreeMap<String, String>| -> Result<bool> {
            let assigned = annotations.get(SANDBOX_ANNOTATION);
            let valid_id = assigned.filter(|id| crate::home_volume::identifier(id));
            if valid_id.is_some_and(|id| sandbox_ids.contains(id)) {
                return Ok(true);
            }
            if let Some(encoded) = annotations.get(NATIVE_HOME_ANNOTATION) {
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
                if sandbox_ids.contains(&origin.claim.request.home.sandbox_id) {
                    return Ok(true);
                }
            }
            if assigned.is_some() && valid_id.is_none() {
                return Err(unavailable(
                    "native Sandbox ID is invalid and cannot be attributed",
                ));
            }
            Ok(false)
        };
        let mut present = Vec::new();
        let mut claim_uids = BTreeSet::new();
        for raw_claim in complete(&self.claims).await? {
            let Some(claim) = claim_inventory::parse_claim(&self.config, &raw_claim)? else {
                continue;
            };
            if sandbox_ids.contains(&claim.request.home.sandbox_id) {
                present.push(format!("claim:{}", claim.name));
                claim_uids.insert(claim.uid);
            }
        }
        let mut member_uids = BTreeSet::new();
        let mut member_homes = BTreeSet::new();
        let members = complete(&self.members).await?;
        // Every live member, scoped or not: a child owned by any other member
        // UID has lost the parent that could attribute it.
        let live: BTreeSet<String> = members.iter().filter_map(|member| member.uid()).collect();
        for member in members {
            if owners(&member)
                .iter()
                .any(|owner| claim_uids.contains(&owner.uid))
                || scoped(member.annotations())?
            {
                present.push(format!("sandbox:{}", member.name_any()));
                member_homes.insert(format!("home-{}", member.name_any()));
                member_uids.extend(member.uid());
            }
        }
        // A child whose owning member is gone cannot be attributed: it may be
        // a scoped Sandbox's Pod or PVC still terminating, so nothing is proved.
        let orphaned =
            |references: &[k8s_openapi::apimachinery::pkg::apis::meta::v1::OwnerReference]| {
                references.iter().any(|owner| {
                    owner.api_version == SANDBOX_API
                        && owner.kind == "Sandbox"
                        && !live.contains(&owner.uid)
                })
            };
        for pod in complete(&self.pods).await? {
            if owners(&pod)
                .iter()
                .any(|owner| member_uids.contains(&owner.uid))
                || scoped(pod.annotations())?
            {
                present.push(format!("pod:{}", pod.name_any()));
            } else if orphaned(owners(&pod)) {
                return Err(unavailable(
                    "a native Pod outlived its Sandbox and cannot be attributed",
                ));
            }
        }
        for volume in complete(&self.volumes).await? {
            if owners(&volume)
                .iter()
                .any(|owner| member_uids.contains(&owner.uid))
                || member_homes.contains(&volume.name_any())
                || scoped(volume.annotations())?
            {
                present.push(format!("pvc:{}", volume.name_any()));
            } else if orphaned(owners(&volume)) {
                return Err(unavailable(
                    "a native PVC outlived its Sandbox and cannot be attributed",
                ));
            }
        }
        Ok(present)
    }
}

#[cfg(test)]
#[path = "sandbox_census_tests.rs"]
mod tests;

//! Every native resource still attributed to the scoped CMA Sandboxes.

use std::collections::{BTreeMap, BTreeSet};

use cma_runtime_wire::home_volume::identifier;
use k8s_openapi::{
    api::core::v1::PersistentVolumeClaim, apimachinery::pkg::apis::meta::v1::OwnerReference,
};
use kube::{api::DynamicObject, Api, ResourceExt};

use super::{
    association::owners,
    cleanup_inventory::{complete, CleanupInventoryError},
    sandbox_census_policy::{
        census_annotation_outcome, census_any_reference, census_bypasses_annotation,
        census_direct_id_matches, census_orphaned_owner,
    },
    NATIVE_HOME_ANNOTATION,
};

const SANDBOX_ANNOTATION: &str = "cma/sandbox";

pub struct CensusResources<'a> {
    pub claims: &'a Api<DynamicObject>,
    pub members: &'a Api<DynamicObject>,
    pub pods: &'a Api<DynamicObject>,
    pub volumes: &'a Api<PersistentVolumeClaim>,
}

pub struct CensusClaim {
    pub name: String,
    pub uid: String,
    pub sandbox_id: String,
}

pub enum CensusError<E> {
    Inventory(CleanupInventoryError),
    Authority(E),
}

// formal: blocked — Preserve the complete Claim, member, Pod and PVC census. | Kubernetes LIST, BTreeSet and typed authority callbacks | Preserve exact kind order, scoped membership, lazy annotations and orphan refusal; a failed listing may not return partial results. | native_sandbox_census::census_requires_complete_lists_and_exact_attribution
pub async fn sandbox_census<E>(
    resources: CensusResources<'_>,
    sandbox_ids: &BTreeSet<String>,
    parse_claim: impl Fn(&DynamicObject) -> Result<Option<CensusClaim>, E>,
    validate_origin: impl Fn(&str) -> Result<String, E>,
) -> Result<Vec<String>, CensusError<E>> {
    let scoped = |annotations: &BTreeMap<String, String>| {
        scoped_annotations(annotations, sandbox_ids, &validate_origin)
    };
    let mut present = Vec::new();
    let mut claim_uids = BTreeSet::new();
    for raw_claim in complete(resources.claims)
        .await
        .map_err(CensusError::Inventory)?
    {
        let Some(claim) = parse_claim(&raw_claim).map_err(CensusError::Authority)? else {
            continue;
        };
        if sandbox_ids.contains(&claim.sandbox_id) {
            present.push(format!("claim:{}", claim.name));
            claim_uids.insert(claim.uid);
        }
    }
    let mut member_uids = BTreeSet::new();
    let mut member_homes = BTreeSet::new();
    let members = complete(resources.members)
        .await
        .map_err(CensusError::Inventory)?;
    // Include foreign members when deciding whether a child lost its parent.
    let live: BTreeSet<String> = members.iter().filter_map(|member| member.uid()).collect();
    for member in members {
        let claim_owners: Vec<_> = owners(&member)
            .iter()
            .map(|owner| claim_uids.contains(&owner.uid))
            .collect();
        let owned = census_any_reference(&claim_owners);
        if census_bypasses_annotation(owned, false) || scoped(member.annotations())? {
            present.push(format!("sandbox:{}", member.name_any()));
            member_homes.insert(format!("home-{}", member.name_any()));
            member_uids.extend(member.uid());
        }
    }
    let orphaned = |references: &[OwnerReference]| {
        let observations: Vec<_> = references
            .iter()
            .map(|owner| {
                census_orphaned_owner(&owner.api_version, &owner.kind, live.contains(&owner.uid))
            })
            .collect();
        census_any_reference(&observations)
    };
    for pod in complete(resources.pods)
        .await
        .map_err(CensusError::Inventory)?
    {
        let references = owners(&pod);
        let member_owners: Vec<_> = references
            .iter()
            .map(|owner| member_uids.contains(&owner.uid))
            .collect();
        let owned = census_any_reference(&member_owners);
        if census_bypasses_annotation(owned, false) || scoped(pod.annotations())? {
            present.push(format!("pod:{}", pod.name_any()));
        } else if orphaned(references) {
            return Err(CensusError::Inventory(CleanupInventoryError::Unavailable(
                "a native Pod outlived its Sandbox and cannot be attributed",
            )));
        }
    }
    for volume in complete(resources.volumes)
        .await
        .map_err(CensusError::Inventory)?
    {
        let references = owners(&volume);
        let member_owners: Vec<_> = references
            .iter()
            .map(|owner| member_uids.contains(&owner.uid))
            .collect();
        let owned = census_any_reference(&member_owners);
        let named_home = !owned && member_homes.contains(&volume.name_any());
        if census_bypasses_annotation(owned, named_home) || scoped(volume.annotations())? {
            present.push(format!("pvc:{}", volume.name_any()));
        } else if orphaned(references) {
            return Err(CensusError::Inventory(CleanupInventoryError::Unavailable(
                "a native PVC outlived its Sandbox and cannot be attributed",
            )));
        }
    }
    Ok(present)
}

// formal: blocked — Attribute native annotations in the original lazy order. | Kubernetes annotation map, Wire identifier and typed origin validation | A valid scoped direct ID bypasses validation. A checked scoped origin can attribute an invalid direct ID. Other malformed evidence refuses absence. | native_sandbox_census::census_uses_origin_only_when_direct_evidence_is_insufficient
fn scoped_annotations<E>(
    annotations: &BTreeMap<String, String>,
    sandbox_ids: &BTreeSet<String>,
    validate_origin: impl Fn(&str) -> Result<String, E>,
) -> Result<bool, CensusError<E>> {
    let assigned = annotations.get(SANDBOX_ANNOTATION);
    let direct_valid = assigned.map(|id| identifier(id));
    let direct_scoped = assigned.is_some_and(|id| sandbox_ids.contains(id));
    if census_direct_id_matches(direct_valid, direct_scoped) {
        return Ok(true);
    }
    let origin_scoped = annotations
        .get(NATIVE_HOME_ANNOTATION)
        .map(|encoded| validate_origin(encoded).map(|sandbox_id| sandbox_ids.contains(&sandbox_id)))
        .transpose()
        .map_err(CensusError::Authority)?
        .unwrap_or(false);
    census_annotation_outcome(direct_valid, origin_scoped).map_err(|()| {
        CensusError::Inventory(CleanupInventoryError::Unavailable(
            "native Sandbox ID is invalid and cannot be attributed",
        ))
    })
}

use super::{
    rejected,
    retirement_inventory::{associated, owners},
    AgentSandboxPools, NativePoolBinding, NativePoolClaim, Result, API_VERSION,
    NATIVE_HOME_ANNOTATION, RUNTIME_REQUEST_ANNOTATION,
};
use k8s_openapi::api::core::v1::PersistentVolumeClaim;
use kube::{api::DynamicObject, Resource, ResourceExt};
use std::collections::{BTreeMap, BTreeSet};

pub(super) const POOL_LABEL: &str = "agents.x-k8s.io/warm-pool-sandbox";
const ASSIGNMENT: &str = "agents.x-k8s.io/sandbox-name";
pub(super) const CLAIM_UID_LABEL: &str = "agents.x-k8s.io/claim-uid";

pub(super) fn warm_pool_label_matches<K: Resource>(
    resource: &K,
    pool_name: &str,
    pool_hash: &str,
) -> bool {
    resource
        .labels()
        .get(POOL_LABEL)
        .is_some_and(|value| value == pool_hash || value == pool_name)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct UnclaimedSpare {
    pub(super) name: String,
    pub(super) uid: String,
    pub(super) resource_version: String,
    pub(super) deleting: bool,
    pub(super) has_pool_label: bool,
}

impl AgentSandboxPools {
    pub(super) fn prove_drain_assignment(
        &self,
        binding: &NativePoolBinding,
        expected: &NativePoolClaim,
        claim: &DynamicObject,
        member: &DynamicObject,
        members: &[DynamicObject],
    ) -> Result<()> {
        let name = member.name_any();
        self.cleanup_member(member, expected)?;
        prove_detached_from_pool(binding, claim, member)?;
        if expected.request.pool != *binding
            || member
                .data
                .pointer("/spec/podTemplate/metadata/labels/agents.x-k8s.io~1claim-uid")
                .and_then(|label| label.as_str())
                != Some(&expected.uid)
            || members.iter().any(|other| {
                other.name_any() != name
                    && owners(other)
                        .iter()
                        .any(|owner| owner.uid == expected.uid || owner.name == expected.name)
            })
        {
            return Err(rejected("native drain Claim ownership is ambiguous"));
        }
        Ok(())
    }
}

/// Proves a claimed Sandbox has been re-parented away from the SandboxWarmPool
/// and stripped of its warm-pool selector label, so downscaling `spec.replicas`
/// to zero can never delete or rotate it.
pub(super) fn prove_detached_from_pool(
    binding: &NativePoolBinding,
    claim: &DynamicObject,
    member: &DynamicObject,
) -> Result<()> {
    let name = member.name_any();
    let pool_hash = super::super::pods::name_hash(&binding.name);
    if member.metadata.deletion_timestamp.is_some()
        || assignment_names(claim).any(|assigned| assigned != name)
    {
        return Err(rejected(
            "native drain retained Sandbox is terminating or its assignment changed",
        ));
    }
    if member.labels().contains_key(POOL_LABEL)
        || member
            .labels()
            .values()
            .any(|value| value == &pool_hash || value == &binding.name)
        || owners(member).iter().any(|owner| {
            owner.uid == binding.uid
                || owner.name == binding.name
                || owner.kind == "SandboxWarmPool"
        })
    {
        return Err(crate::AdapterError::NativePoolDrainAttachedMember);
    }
    Ok(())
}

/// Proves every other Sandbox associated with this pool is strictly an
/// unclaimed spare with no Claim owner or retained-home authority, returning
/// its UID and resourceVersion for fenced deletion once the pool is removed.
pub(super) fn prove_unclaimed_spare(
    binding: &NativePoolBinding,
    member: &DynamicObject,
) -> Result<Option<UnclaimedSpare>> {
    let pool_hash = super::super::pods::name_hash(&binding.name);
    let has_pool_label = warm_pool_label_matches(member, &binding.name, &pool_hash);
    let pool_associated = associated(member, binding) || has_pool_label;
    if !pool_associated {
        return Ok(None);
    }
    let foreign_owner = owners(member).iter().any(|owner| {
        owner.api_version != API_VERSION
            || owner.kind != "SandboxWarmPool"
            || owner.name != binding.name
            || owner.uid != binding.uid
    });
    if foreign_owner
        || member.annotations().contains_key(NATIVE_HOME_ANNOTATION)
        || member
            .annotations()
            .contains_key(RUNTIME_REQUEST_ANNOTATION)
        || member
            .annotations()
            .contains_key(super::super::SPEC_ANNOTATION)
        || member.labels().contains_key(CLAIM_UID_LABEL)
        || member
            .data
            .pointer("/spec/podTemplate/metadata/labels/agents.x-k8s.io~1claim-uid")
            .is_some()
    {
        return Err(crate::AdapterError::NativePoolDrainAttachedMember);
    }
    let uid = member
        .uid()
        .filter(|value| !value.is_empty())
        .ok_or_else(|| rejected("native drain spare Sandbox has no UID"))?;
    let resource_version = member
        .resource_version()
        .filter(|value| !value.is_empty())
        .ok_or_else(|| rejected("native drain spare Sandbox has no resource version"))?;
    Ok(Some(UnclaimedSpare {
        name: member.name_any(),
        uid,
        resource_version,
        deleting: member.metadata.deletion_timestamp.is_some(),
        has_pool_label,
    }))
}

/// Checks whether any unowned Pod or PVC belonging to this pool or to a
/// missing spare Sandbox is still terminating.
pub(super) fn has_spare_dependents(
    binding: &NativePoolBinding,
    members: &[DynamicObject],
    volumes: &[PersistentVolumeClaim],
    pods: &[DynamicObject],
    owned_member_uids: &BTreeMap<String, String>,
    adopted_member_uids: &BTreeMap<String, String>,
    owned_volume_uids: &BTreeSet<String>,
) -> Result<bool> {
    let pool_hash = super::super::pods::name_hash(&binding.name);
    for volume in volumes {
        if volume
            .uid()
            .as_deref()
            .is_some_and(|uid| owned_volume_uids.contains(uid))
        {
            continue;
        }
        if owners(volume).iter().any(|owner| {
            adopted_member_uids
                .get(&owner.uid)
                .is_some_and(|name| name == &owner.name && owner.kind == "Sandbox")
        }) {
            continue;
        }
        if associated(volume, binding)
            || dependent_spare(volume, members, owned_member_uids, binding, &pool_hash)?
        {
            return Ok(true);
        }
    }
    for pod in pods {
        let pod_owners = owners(pod);
        let owned_pod = pod_owners.len() == 1
            && pod_owners.iter().all(|owner| {
                owned_member_uids.get(&owner.uid).is_some_and(|name| {
                    name == &owner.name
                        && owner.kind == "Sandbox"
                        && owner.api_version == "agents.x-k8s.io/v1beta1"
                        && owner.controller == Some(true)
                })
            });
        if owned_pod {
            continue;
        }
        if associated(pod, binding)
            || dependent_spare(pod, members, owned_member_uids, binding, &pool_hash)?
        {
            return Ok(true);
        }
    }
    Ok(false)
}

fn dependent_spare<K: Resource>(
    resource: &K,
    members: &[DynamicObject],
    owned_member_uids: &BTreeMap<String, String>,
    binding: &NativePoolBinding,
    pool_hash: &str,
) -> Result<bool> {
    for owner in owners(resource) {
        if owner.kind != "Sandbox" || !owner.api_version.starts_with("agents.x-k8s.io/") {
            continue;
        }
        if owned_member_uids.contains_key(&owner.uid) {
            return Err(rejected(
                "native drain found an unrecorded retained dependent",
            ));
        }
        let Some(member) = members
            .iter()
            .find(|m| m.uid().as_deref() == Some(&owner.uid) && m.name_any() == owner.name)
        else {
            return Ok(true);
        };
        if associated(member, binding) || warm_pool_label_matches(member, &binding.name, pool_hash)
        {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(super) fn assignment_names(claim: &DynamicObject) -> impl Iterator<Item = &str> {
    [
        claim
            .data
            .pointer("/status/sandbox/name")
            .and_then(|v| v.as_str()),
        claim.annotations().get(ASSIGNMENT).map(String::as_str),
        claim.labels().get(ASSIGNMENT).map(String::as_str),
    ]
    .into_iter()
    .flatten()
}

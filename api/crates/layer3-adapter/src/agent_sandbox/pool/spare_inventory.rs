use super::{
    rejected,
    retirement_inventory::{associated, owners},
    AgentSandboxPools, NativePoolBinding, NativePoolClaim, Result, API_VERSION,
    NATIVE_HOME_ANNOTATION, RUNTIME_REQUEST_ANNOTATION,
};
use kube::{api::DynamicObject, ResourceExt};

const POOL_LABEL: &str = "agents.x-k8s.io/warm-pool-sandbox";
const ASSIGNMENT: &str = "agents.x-k8s.io/sandbox-name";
const CLAIM_UID_LABEL: &str = "agents.x-k8s.io/claim-uid";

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
        || member.labels().contains_key(POOL_LABEL)
        || member
            .labels()
            .values()
            .any(|value| value == &pool_hash || value == &binding.name)
        || owners(member).iter().any(|owner| {
            owner.uid == binding.uid
                || owner.name == binding.name
                || owner.kind == "SandboxWarmPool"
        })
        || assignment_names(claim).any(|assigned| assigned != name)
    {
        return Err(rejected(
            "native drain retained Sandbox is still attached to warm pool",
        ));
    }
    Ok(())
}

/// Proves every other Sandbox associated with this pool is strictly an
/// unclaimed spare with no Claim owner or retained-home authority.
pub(super) fn prove_unclaimed_spare(
    binding: &NativePoolBinding,
    member: &DynamicObject,
) -> Result<()> {
    let pool_hash = super::super::pods::name_hash(&binding.name);
    let pool_associated = associated(member, binding)
        || member
            .labels()
            .get(POOL_LABEL)
            .is_some_and(|value| value == &pool_hash || value == &binding.name);
    if !pool_associated {
        return Ok(());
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
        || member.labels().contains_key(CLAIM_UID_LABEL)
        || member
            .data
            .pointer("/spec/podTemplate/metadata/labels/agents.x-k8s.io~1claim-uid")
            .is_some()
    {
        return Err(rejected(
            "native drain found a claimed or unrecorded Sandbox attached to the pool",
        ));
    }
    Ok(())
}

fn assignment_names(claim: &DynamicObject) -> impl Iterator<Item = &str> {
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

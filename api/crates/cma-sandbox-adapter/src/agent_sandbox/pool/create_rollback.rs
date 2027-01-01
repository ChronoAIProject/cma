//! Complete provider evidence for cold and prepared Claim rollback.
use std::{collections::BTreeSet, future::Future};

use kube::{api::DynamicObject, Api, ResourceExt};

use crate::runtime_dispatch_policy::contains_original_pod_owner;

use super::{
    cleanup::NativePoolMember,
    create_rollback_policy::{
        claim_rollback_has_claim_owner, claim_rollback_has_member, claim_rollback_member_blocks,
    },
};
use crate::agent_sandbox::{
    allocation_rollback::controller_absence_version, lifecycle::LifecycleError,
};

pub struct ClaimFinalityVersions {
    pub claim: String,
    pub controller: String,
    pub pods: String,
}

// formal: blocked — Resolve the original Claim only and qualify its readback before returning. | Kubernetes named GET and typed journal callback | Keep missing Claim distinct from a present Claim that fails original authority. | agent_sandbox::allocation_rollback::tests::fenced_create_waits_for_lost_post_and_owned_pods_then_replays_delete
pub async fn read_original_claim<E, Claim, Readback>(
    claims: &Api<DynamicObject>,
    name: &str,
    observe: impl FnOnce(DynamicObject) -> Readback,
) -> Result<Option<Claim>, E>
where
    E: From<LifecycleError>,
    Readback: Future<Output = Result<Claim, E>>,
{
    match claims
        .get_opt(name)
        .await
        .map_err(LifecycleError::Provider)?
    {
        Some(actual) => Ok(Some(observe(actual).await?)),
        None => Ok(None),
    }
}

// formal: blocked — Require the existing parent, Pod, complete recorded_member member and Claim absence in order. | Kubernetes named GETs and durable cleanup callbacks | The final custody confirmation uses the original guard after the second Claim read. | agent_sandbox::allocation_rollback::tests::fenced_create_waits_for_lost_post_and_owned_pods_then_replays_delete
pub async fn finish_claim_rollback<E: From<LifecycleError>>(
    claims: &Api<DynamicObject>,
    members: &Api<DynamicObject>,
    namespace: &str,
    claim_name: &str,
    claim_uid: &str,
    assigned_member: Option<&str>,
    captured_members: &[NativePoolMember],
    cleanup_parents: impl Future<Output = Result<Option<&'static str>, E>>,
    observe_pods: impl Future<Output = Result<Option<String>, E>>,
    confirm: impl Future<Output = Result<(), E>>,
) -> Result<Option<ClaimFinalityVersions>, E> {
    if cleanup_parents.await?.is_some() {
        return Ok(None);
    }
    let Some(claim) = controller_absence_version(claims, claim_name)
        .await
        .map_err(LifecycleError::Provider)?
    else {
        return Ok(None);
    };
    let Some(pods) = observe_pods.await? else {
        return Ok(None);
    };
    let member_identities: Vec<_> = captured_members
        .iter()
        .map(|member| (member.name.as_str(), member.uid.as_str()))
        .collect();
    // A member that appeared during Pod observation must block finality.
    let names: BTreeSet<&str> = std::iter::once(claim_name)
        .chain(assigned_member)
        .chain(captured_members.iter().map(|member| member.name.as_str()))
        .collect();
    for name in names {
        if let Some(member) = members
            .get_opt(name)
            .await
            .map_err(LifecycleError::Provider)?
        {
            let observed_name = member.name_any();
            let recorded_member =
                claim_rollback_has_member(&member_identities, &observed_name, None);
            let owned = contains_original_pod_owner(
                member
                    .owner_references()
                    .iter()
                    .map(|owner| owner.uid.as_str()),
                claim_uid,
            );
            if claim_rollback_member_blocks(
                member.metadata.namespace.as_deref(),
                namespace,
                &observed_name,
                claim_name,
                recorded_member,
                owned,
            ) {
                return Ok(None);
            }
        }
    }
    if controller_absence_version(claims, claim_name)
        .await
        .map_err(LifecycleError::Provider)?
        .is_none()
    {
        return Ok(None);
    }
    confirm.await?;
    Ok(Some(ClaimFinalityVersions {
        claim,
        controller: "absent-get".into(),
        pods,
    }))
}

// formal: blocked — Finalize the same refused Claim only after independent provider absence and the current refusal guard. | Kubernetes named Claim and member GET, metadata Pod GET and durable fence | Keep the second Claim version as the exact witness. | agent_sandbox::allocation_rollback::tests::definitive_create_refusal_settles_without_deleting_an_allocation
pub async fn finish_refused_claim<E: From<LifecycleError>>(
    claims: &Api<DynamicObject>,
    members: &Api<DynamicObject>,
    pods: &Api<DynamicObject>,
    namespace: &str,
    claim_name: &str,
    confirm: impl Future<Output = Result<(), E>>,
) -> Result<Option<ClaimFinalityVersions>, E> {
    if controller_absence_version(claims, claim_name)
        .await
        .map_err(LifecycleError::Provider)?
        .is_none()
    {
        return Ok(None);
    }
    if let Some(member) = members
        .get_opt(claim_name)
        .await
        .map_err(LifecycleError::Provider)?
    {
        let owners: Vec<_> = member
            .owner_references()
            .iter()
            .map(|owner| (owner.kind.as_str(), owner.name.as_str()))
            .collect();
        let owned = claim_rollback_has_claim_owner(&owners, claim_name);
        if claim_rollback_member_blocks(
            member.metadata.namespace.as_deref(),
            namespace,
            &member.name_any(),
            claim_name,
            false,
            owned,
        ) {
            return Ok(None);
        }
    }
    if pods
        .get_metadata_opt(claim_name)
        .await
        .map_err(LifecycleError::Provider)?
        .is_some()
    {
        return Ok(None);
    }
    let Some(claim) = controller_absence_version(claims, claim_name)
        .await
        .map_err(LifecycleError::Provider)?
    else {
        return Ok(None);
    };
    confirm.await?;
    Ok(Some(ClaimFinalityVersions {
        claim,
        controller: "absent-get".into(),
        pods: "absent-get".into(),
    }))
}

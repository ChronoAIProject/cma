//! Provider cleanup for the original retained Claim/member/PVC plan.
use std::future::Future;

use k8s_openapi::api::core::v1::PersistentVolumeClaim;
use kube::{
    api::{DeleteParams, DynamicObject, Preconditions},
    Api, ResourceExt,
};
use serde::{Deserialize, Serialize};

use super::cleanup_policy::{
    claim_capture_route, cleanup_first_named_member, cleanup_member_capture,
    cleanup_owned_volume_route, cleanup_parent_effects, cleanup_parent_pending,
    cleanup_recorded_uid, cleanup_replan_pending, cleanup_volume_replaced, ClaimCapture,
    CleanupParentEffects, CleanupParentObservation, CleanupPlanStage, MemberCapture, VolumeRoute,
};
use crate::agent_sandbox::lifecycle::{delete_parameters, LifecycleError};
use crate::agent_sandbox::lifecycle_policy::lifecycle_missing_delete;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativePoolMember {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pvc_uid: Option<String>,
    pub name: String,
    pub uid: String,
}

impl NativePoolMember {
    // formal: no decision — Preserve the same three captured identifiers.
    pub fn new(name: String, identity: String, storage_identity: Option<String>) -> Self {
        Self {
            pvc_uid: storage_identity,
            name,
            uid: identity,
        }
    }
}

pub use super::cleanup_policy::CleanupCause;

pub struct CleanupPlan<Claim> {
    pub claim: Option<Claim>,
    pub members: Vec<NativePoolMember>,
}

pub struct ClaimIdentity<'a> {
    pub uid: &'a str,
    pub member: Option<&'a str>,
}

// formal: no decision — Carry the original fixed cleanup refusal.
fn rejected(detail: &'static str) -> LifecycleError {
    LifecycleError::Rejected(detail)
}

// formal: no decision — Carry the original fixed pending cleanup text.
fn unavailable(detail: &'static str) -> LifecycleError {
    LifecycleError::Unavailable(detail)
}

// formal: blocked — Capture the exact retained Claim and members before inspecting PVCs. | Kubernetes named provider reads and Layer 3 receipt callbacks | Preserve Claim identity, member replacement refusal, optional PVC capture and sorted output. | agent_sandbox::pool::cleanup_tests::unadmitted_cleanup_records_member_before_delete_and_waits_for_orphan_pods_before_pvc
pub async fn plan_cleanup<Claim, E, ReadMembers>(
    claims: &Api<DynamicObject>,
    claims_name: &str,
    volumes: &Api<PersistentVolumeClaim>,
    mut plan: CleanupPlan<Claim>,
    native: bool,
    receive_claim: impl FnOnce(&DynamicObject) -> Result<Claim, E>,
    claim_identity: impl Fn(&Claim) -> ClaimIdentity<'_>,
    read_members: impl FnOnce(Claim) -> ReadMembers,
    qualify_volume: impl Fn(&PersistentVolumeClaim, &Claim, &NativePoolMember, &str) -> Result<(), E>,
) -> Result<CleanupPlan<Claim>, E>
where
    E: From<LifecycleError>,
    ReadMembers: Future<Output = Result<(Claim, Vec<NativePoolMember>), E>>,
{
    if let Some(mut actual) = claims
        .get_opt(claims_name)
        .await
        .map_err(LifecycleError::Provider)?
    {
        actual.metadata.deletion_timestamp = None;
        let current = receive_claim(&actual)?;
        let recorded = plan.claim.as_ref().map(&claim_identity);
        let observed = claim_identity(&current);
        match claim_capture_route(
            recorded.map(|identity| (identity.uid, identity.member)),
            (observed.uid, observed.member),
        ) {
            ClaimCapture::Replace => plan.claim = Some(current),
            ClaimCapture::Keep => {}
            ClaimCapture::Refuse => {
                return Err(rejected("native cleanup claim identity changed").into())
            }
        }
    }
    if let Some(claim) = plan.claim.take() {
        let (claim, observed_members) = read_members(claim).await?;
        for member in observed_members {
            let names: Vec<_> = plan
                .members
                .iter()
                .map(|prior| prior.name.as_str())
                .collect();
            if let Some(index) = cleanup_first_named_member(&names, &member.name) {
                let prior = &mut plan.members[index];
                match cleanup_member_capture(
                    (&prior.uid, prior.pvc_uid.as_deref()),
                    (&member.uid, member.pvc_uid.as_deref()),
                ) {
                    MemberCapture::Refuse => {
                        return Err(rejected("native cleanup member was replaced").into())
                    }
                    MemberCapture::Capture => prior.pvc_uid = member.pvc_uid,
                    MemberCapture::Keep => {}
                }
            } else {
                plan.members.push(member);
            }
        }

        // A PVC can appear after its Sandbox disappeared. Capture its exact controller UID.
        for member in &mut plan.members {
            let Some(mut volume) = volumes
                .get_opt(&format!("home-{}", member.name))
                .await
                .map_err(LifecycleError::Provider)?
            else {
                continue;
            };
            let uid = volume
                .uid()
                .ok_or_else(|| rejected("native PVC UID missing"))?;
            if cleanup_volume_replaced(member.pvc_uid.as_deref(), &uid) {
                return Err(rejected("native cleanup PVC was replaced").into());
            }
            if matches!(
                cleanup_owned_volume_route(
                    native,
                    volume
                        .metadata
                        .owner_references
                        .as_ref()
                        .map_or(0, Vec::len)
                ),
                VolumeRoute::Retained
            ) {
                continue;
            }
            volume.metadata.deletion_timestamp = None;
            qualify_volume(&volume, &claim, member, &uid)?;
            member.pvc_uid = Some(uid);
        }
        plan.claim = Some(claim);
    }
    plan.members
        .sort_by(|left, right| left.name.cmp(&right.name));
    Ok(plan)
}

// formal: blocked — Replan and prove the original parents before permitting volume cleanup. | Kubernetes Claim/member state, the original typed checkpoint and rollback guard | Persist new identities first, stop permanent-release Pods before Claim deletion, and recheck completeness after all original member mutations. | native_pool_cleanup::cleanup_parents_preserves_cause_and_read_order
pub async fn cleanup_parents<
    'a,
    E,
    Plan,
    Claim,
    Guard: Copy,
    Replan,
    Stop,
    Delete,
    Confirm,
    ReadMembers,
>(
    members: &Api<DynamicObject>,
    original: &Plan,
    claim: Option<&'a Claim>,
    captured: &'a [NativePoolMember],
    cause: CleanupCause<Guard>,
    mut replan: impl FnMut() -> Replan,
    equal_plan: impl Fn(&Plan, &Plan) -> bool,
    mut stop_member: impl FnMut(&'a NativePoolMember) -> Stop,
    delete_claim: impl FnOnce(&'a Claim, Option<Guard>) -> Delete,
    qualify_member: impl Fn(&DynamicObject, &Claim) -> Result<(), E>,
    mut confirm: impl FnMut(Guard) -> Confirm,
    claim_present: impl Future<Output = Result<bool, E>>,
    read_remaining_members: impl FnOnce(&'a Claim) -> ReadMembers,
) -> Result<Option<&'static str>, E>
where
    E: From<LifecycleError>,
    Replan: Future<Output = Result<Plan, E>>,
    Stop: Future<Output = Result<(), E>>,
    Delete: Future<Output = Result<(), E>>,
    Confirm: Future<Output = Result<(), E>>,
    ReadMembers: Future<Output = Result<usize, E>>,
{
    if let Some(reason) = cleanup_replan_pending(
        CleanupPlanStage::BeforeDelete,
        equal_plan(&replan().await?, original),
    ) {
        return Ok(Some(reason));
    }
    if let Some(claim) = claim {
        let guard = match cleanup_parent_effects(cause) {
            CleanupParentEffects::StopPods => {
                for member in captured {
                    stop_member(member).await?;
                }
                None
            }
            CleanupParentEffects::Delete(guard) => guard,
        };
        delete_claim(claim, guard).await?;
        for member in captured {
            let Some(actual) = members
                .get_opt(&member.name)
                .await
                .map_err(LifecycleError::Provider)?
            else {
                continue;
            };
            qualify_member(&actual, claim)?;
            if !cleanup_recorded_uid(actual.metadata.uid.as_deref(), Some(&member.uid)) {
                return Err(rejected("native cleanup member UID changed").into());
            }
            if actual.metadata.deletion_timestamp.is_some() {
                continue;
            }
            let params = delete_parameters(&actual);
            if let Some(guard) = guard {
                confirm(guard).await?;
            }
            match members.delete(&member.name, &params).await {
                Ok(_) => (),
                Err(kube::Error::Api(error)) if lifecycle_missing_delete(error.code) => (),
                Err(error) => return Err(LifecycleError::Provider(error).into()),
            }
        }
    }
    if let Some(reason) = cleanup_replan_pending(
        CleanupPlanStage::AfterDelete,
        equal_plan(&replan().await?, original),
    ) {
        return Ok(Some(reason));
    }
    if let Some(reason) =
        cleanup_parent_pending(CleanupParentObservation::Claim(claim_present.await?))
    {
        return Ok(Some(reason));
    }
    match claim {
        Some(claim) => Ok(cleanup_parent_pending(CleanupParentObservation::Members(
            read_remaining_members(claim).await?,
        ))),
        None => Ok(None),
    }
}

// formal: blocked — Keep native GC and retained Home apart from owned legacy PVC deletion. | Kubernetes PVC state and opaque typed Home validators | Check the original captured UID, preserve pending GC, fence every legacy deletion by UID and version, then prove absence. | agent_sandbox::pool::cleanup_tests::unadmitted_cleanup_records_member_before_delete_and_waits_for_orphan_pods_before_pvc
pub async fn cleanup_owned_volumes<Claim, E>(
    volumes: &Api<PersistentVolumeClaim>,
    native: bool,
    claim: Option<&Claim>,
    captured: &[NativePoolMember],
    validate_native: impl Fn(&PersistentVolumeClaim, &Claim, &NativePoolMember, &str) -> Result<(), E>,
    validate_retained: impl Fn(&PersistentVolumeClaim, &Claim, &NativePoolMember) -> Result<(), E>,
    validate_legacy: impl Fn(&PersistentVolumeClaim, &Claim, &NativePoolMember, &str) -> Result<(), E>,
) -> Result<(), E>
where
    E: From<LifecycleError>,
{
    let Some(claim) = claim else {
        return Ok(());
    };
    for member in captured {
        let name = format!("home-{}", member.name);
        let Some(volume) = volumes
            .get_opt(&name)
            .await
            .map_err(LifecycleError::Provider)?
        else {
            continue;
        };
        match cleanup_owned_volume_route(
            native,
            volume
                .metadata
                .owner_references
                .as_ref()
                .map_or(0, Vec::len),
        ) {
            VolumeRoute::Native => {
                let Some(uid) = member.pvc_uid.as_deref() else {
                    return Err(rejected(
                        "native cleanup PVC identity was not durably captured or changed",
                    )
                    .into());
                };
                if !cleanup_recorded_uid(volume.metadata.uid.as_deref(), Some(uid)) {
                    return Err(rejected(
                        "native cleanup PVC identity was not durably captured or changed",
                    )
                    .into());
                }
                let mut observed = volume.clone();
                observed.metadata.deletion_timestamp = None;
                validate_native(&observed, claim, member, uid)?;
                return Err(
                    unavailable("controller-owned PVC garbage collection remains pending").into(),
                );
            }
            VolumeRoute::Retained => {
                validate_retained(&volume, claim, member)?;
                continue;
            }
            VolumeRoute::Owned => {}
        }
        let uid = member.pvc_uid.as_deref().ok_or_else(|| {
            unavailable("native cleanup volume identity must be checkpointed first")
        })?;
        let mut observed = volume.clone();
        observed.metadata.deletion_timestamp = None;
        validate_legacy(&observed, claim, member, uid)?;
        if volume.metadata.deletion_timestamp.is_none() {
            let params = DeleteParams {
                preconditions: Some(Preconditions {
                    uid: volume.uid(),
                    resource_version: volume.resource_version(),
                }),
                ..Default::default()
            };
            match volumes.delete(&name, &params).await {
                Ok(_) => (),
                Err(kube::Error::Api(error)) if lifecycle_missing_delete(error.code) => (),
                Err(error) => return Err(LifecycleError::Provider(error).into()),
            }
        }
        if volumes
            .get_opt(&name)
            .await
            .map_err(LifecycleError::Provider)?
            .is_some()
        {
            return Err(unavailable("native member volume deletion remains pending").into());
        }
    }
    Ok(())
}

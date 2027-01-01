//! Native Home provider discovery and exact named absence observations.

use std::future::Future;

use k8s_openapi::api::core::v1::PersistentVolumeClaim;
use kube::{api::DynamicObject, Api, Client};

use super::native_home_store_policy::{
    native_home_absence_step, native_home_members_absent, native_home_resource_is_sandbox,
    NamedHomeProgress, NamedHomeStage,
};
use crate::agent_sandbox::lifecycle::LifecycleError;
use crate::connection::read_discovery;

// formal: blocked — Verify the original Kubernetes discovery group and Sandbox resource. | Kubernetes discovery and the existing silent-request retry | Read the version first and accept only the exact resource under the same API group. | native_home_store::native_home_discovery_requires_the_sandbox_resource
pub async fn native_home_preflight<E>(
    client: &Client,
    api_error: impl Fn(kube::Error) -> E,
    unavailable: impl Fn(&str) -> E,
) -> Result<(), E> {
    let unanswered = || unavailable("Kubernetes API discovery gave no answer");
    read_discovery("home_version", || client.apiserver_version())
        .await
        .ok_or_else(&unanswered)?
        .map_err(&api_error)?;
    let core = read_discovery("home_sandboxes", || {
        client.list_api_group_resources("agents.x-k8s.io/v1beta1")
    })
    .await
    .ok_or_else(unanswered)?
    .map_err(api_error)?;
    if core
        .resources
        .iter()
        .any(|resource| native_home_resource_is_sandbox(&resource.name))
    {
        Ok(())
    } else {
        Err(unavailable("agents.x-k8s.io/v1beta1 sandboxes CRD missing"))
    }
}

pub struct NativeHomeResources<'a> {
    pub claims: &'a Api<DynamicObject>,
    pub members: &'a Api<DynamicObject>,
    pub volumes: &'a Api<PersistentVolumeClaim>,
}

// formal: blocked — Observe exact native Claim, member and PVC absence in order. | Kubernetes named GET and deferred storage identity | An observed survivor or original error stops before any later read. | native_home_store::native_home_absence_stops_at_the_first_survivor
pub async fn observe_named_home_absence<E>(
    resources: NativeHomeResources<'_>,
    claim: &str,
    member: &str,
    volume_name: impl FnOnce() -> Result<String, E>,
    api_error: impl Fn(kube::Error) -> E,
    unavailable: impl FnOnce(&str) -> E,
) -> Result<(), E> {
    let pending = || unavailable("native Claim, Sandbox and PVC absence is not established");
    let claim = resources.claims.get_opt(claim).await.map_err(&api_error)?;
    let NamedHomeProgress::ReadMember =
        native_home_absence_step(NamedHomeStage::Claim, claim.is_some())
    else {
        return Err(pending());
    };
    let member = resources
        .members
        .get_opt(member)
        .await
        .map_err(&api_error)?;
    let NamedHomeProgress::ReadVolume =
        native_home_absence_step(NamedHomeStage::Member, member.is_some())
    else {
        return Err(pending());
    };
    let volume = resources
        .volumes
        .get_opt(&volume_name()?)
        .await
        .map_err(api_error)?;
    match native_home_absence_step(NamedHomeStage::Volume, volume.is_some()) {
        NamedHomeProgress::Absent => Ok(()),
        _ => Err(pending()),
    }
}

// formal: blocked — Confirm the original Home provider graph and every descendant in order. | Typed authority and Kubernetes observations | A prior refusal, surviving member or unknown evidence prevents asking for volume finality. | native_home_store::home_descendant_reads_stop_after_first_refusal_or_survivor
pub async fn confirm_home_descendants_absent<'a, E, Member, ObserveVolumes>(
    home_absence: impl Future<Output = Result<(), E>>,
    member_name: impl FnOnce() -> Result<&'a str, E>,
    members: impl Future<Output = Result<Vec<Member>, E>>,
    observe_volumes: impl FnOnce(&'a str) -> ObserveVolumes,
) -> Result<(), E>
where
    E: From<LifecycleError>,
    ObserveVolumes: Future<Output = Result<(), E>>,
{
    home_absence.await?;
    let name = member_name()?;
    if !native_home_members_absent(members.await?.len()) {
        return Err(LifecycleError::Unavailable("native allocation still has a Sandbox").into());
    }
    observe_volumes(name).await
}

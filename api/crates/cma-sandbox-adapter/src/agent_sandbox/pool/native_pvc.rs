//! Follow the original native Home PVC annotation or controller link.

use k8s_openapi::api::core::v1::PersistentVolumeClaim;
use kube::{api::DynamicObject, Api, ResourceExt};

use super::{
    native_pvc_policy::{native_pvc_first_controller, native_pvc_owner_uid_matches},
    NATIVE_HOME_ANNOTATION,
};
use crate::agent_sandbox::lifecycle::LifecycleError;

// formal: blocked — Prefer the PVC annotation, otherwise follow the original controller and qualify the returned Home. | Kubernetes owner order, optional member GET and typed Home decoding | Use the first qualifying controller. Preserve absent member or annotation and refuse a changed member UID before decoding. | native_pvc::volume_origin_prefers_annotation_and_qualifies_the_first_controller
pub async fn volume_origin<Origin, E>(
    volume: &PersistentVolumeClaim,
    members: &Api<DynamicObject>,
    decode: impl FnOnce(&str) -> Result<Origin, E>,
    qualify: impl FnOnce(&Origin, &PersistentVolumeClaim) -> Result<(), E>,
) -> Result<Option<Origin>, E>
where
    E: From<LifecycleError>,
{
    if let Some(encoded) = volume.annotations().get(NATIVE_HOME_ANNOTATION) {
        return decode(encoded).map(Some);
    }
    let owners = volume.metadata.owner_references.as_deref().unwrap_or_default();
    let references: Vec<_> = owners.iter().map(|owner| {
        (owner.api_version.as_str(), owner.kind.as_str(), owner.controller)
    }).collect();
    let Some(index) = native_pvc_first_controller(&references) else {
        return Ok(None);
    };
    let owner = &owners[index];
    let Some(member) = members
        .get_opt(&owner.name)
        .await
        .map_err(LifecycleError::Provider)?
    else {
        return Ok(None);
    };
    if !native_pvc_owner_uid_matches(member.metadata.uid.as_deref(), &owner.uid) {
        return Err(LifecycleError::Rejected("native PVC owner was replaced").into());
    }
    let Some(encoded) = member.annotations().get(NATIVE_HOME_ANNOTATION) else {
        return Ok(None);
    };
    let origin = decode(encoded)?;
    qualify(&origin, volume)?;
    Ok(Some(origin))
}

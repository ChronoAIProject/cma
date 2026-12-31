//! Namespace-confined native controller proof for admin diagnostics only.
use kube::{api::DynamicObject, Api, ResourceExt};

use super::metric_controller_policy::{
    controller_identity_matches, controller_route, ControllerIdentity, ControllerRoute,
};
use super::{NATIVE_HOME_ANNOTATION, OWNER_LABEL};

#[derive(Debug)]
pub enum MetricControllerError {
    OwnerAbsent,
    Unsupported,
    IdentityChanged,
    Lookup(kube::Error),
}

// formal: core — Use the observed owner for the named Kubernetes read and check the returned identity against the original member. | agent_sandbox::pool::metric_controller_policy::controller_identity_matches
pub async fn metric_controller(
    member: &DynamicObject,
    namespace: &str,
    deployment: &str,
    pools: &Api<DynamicObject>,
    claims: &Api<DynamicObject>,
) -> Result<(bool, String), MetricControllerError> {
    let refs = member.owner_references();
    let Some(owner) = refs.first() else {
        return Err(MetricControllerError::OwnerAbsent);
    };
    let (api, unassigned) = match controller_route(
        refs.len(),
        owner.controller,
        &owner.api_version,
        &owner.kind,
    ) {
        ControllerRoute::WarmPool => (pools, true),
        ControllerRoute::Claim => (claims, false),
        ControllerRoute::Missing => return Err(MetricControllerError::OwnerAbsent),
        ControllerRoute::Unsupported => return Err(MetricControllerError::Unsupported),
    };
    let parent = api
        .get(&owner.name)
        .await
        .map_err(MetricControllerError::Lookup)?;
    let observed = ControllerIdentity {
        member_namespace: member.metadata.namespace.as_deref(),
        parent_namespace: parent.metadata.namespace.as_deref(),
        uid: parent.metadata.uid.as_deref(),
        deployment: parent.labels().get(OWNER_LABEL).map(String::as_str),
    };
    let expected = ControllerIdentity {
        member_namespace: Some(namespace),
        parent_namespace: Some(namespace),
        uid: Some(&owner.uid),
        deployment: Some(deployment),
    };
    let annotations = member.annotations();
    if !controller_identity_matches(
        observed,
        expected,
        unassigned,
        annotations.contains_key("cma/sandbox"),
        annotations.contains_key(NATIVE_HOME_ANNOTATION),
    ) {
        return Err(MetricControllerError::IdentityChanged);
    }
    Ok((unassigned, owner.uid.clone()))
}

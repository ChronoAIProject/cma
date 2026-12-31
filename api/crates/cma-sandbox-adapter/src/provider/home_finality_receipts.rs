use cma_runtime_wire::{provider_finality::provider_request_digest, runtime_failure::WireValueError};
use k8s_openapi::api::core::v1::PersistentVolumeClaim;
use kube::{
    api::{DeleteParams, Preconditions, PropagationPolicy},
    Api,
};

use super::home_delete_policy::{home_delete_fence, HomeClaimFields};

#[derive(Debug)]
pub struct HomeDeleteAcknowledgement {
    pub resource_version: String,
    pub response_sha256: String,
}

#[derive(Debug)]
pub enum HomeDeleteRequestError {
    Ineligible,
    Kubernetes(kube::Error),
    Digest(WireValueError),
}

// formal: core — Send exactly the reference, UID and resource version selected by the original Home fence. | provider::home_delete_policy::home_delete_fence
pub async fn delete_original_home_claim(
    claims: &Api<PersistentVolumeClaim>,
    recorded: HomeClaimFields<'_>,
    observed: HomeClaimFields<'_>,
    claim: &PersistentVolumeClaim,
) -> Result<HomeDeleteAcknowledgement, HomeDeleteRequestError> {
    let fence = home_delete_fence(
        recorded,
        observed,
        claim.metadata.deletion_timestamp.is_some(),
        claim.metadata.resource_version.as_deref(),
    )
    .ok_or(HomeDeleteRequestError::Ineligible)?;
    let params = DeleteParams {
        preconditions: Some(Preconditions {
            uid: Some(fence.uid.to_owned()),
            resource_version: Some(fence.resource_version.to_owned()),
        }),
        propagation_policy: Some(PropagationPolicy::Foreground),
        ..DeleteParams::default()
    };
    let response = claims
        .delete(fence.reference, &params)
        .await
        .map_err(HomeDeleteRequestError::Kubernetes)?;
    let response_sha256 = response
        .either(
            |claim| provider_request_digest(&claim),
            |status| provider_request_digest(&status),
        )
        .map_err(HomeDeleteRequestError::Digest)?;
    Ok(HomeDeleteAcknowledgement {
        resource_version: fence.resource_version.to_owned(),
        response_sha256,
    })
}

//! Provider half of a numbered Create.

use cma_runtime_wire::{
    provider_finality::provider_request_digest, runtime_failure::WireValueError,
};
use cma_sandbox_contract::create_allocation::AllocationObject;
use kube::{api::DynamicObject, Api, ResourceExt};

use super::{
    allocation_dispatch_policy::{
        allocation_observed_identity_matches, allocation_observed_marker_matches,
        allocation_observed_resource_version, allocation_observed_uid, allocation_terminal_refused,
    },
    connection::single_create_request,
};
use crate::{allocation_create_action, AllocationCreateAction, CreateDisposition};

pub const DISPATCH_ANNOTATION: &str = "cma/create-allocation-dispatch";
const CREATE_ATTEMPT_LIMIT: u8 = 3;

// formal: blocked — Digest the original annotations and spec, omitting only the mutable shutdown fields. | Kubernetes DynamicObject, Serde and Wire digest | Preserve all remaining spec and annotation fields exactly. | native_allocation_dispatch::dispatch_digest_excludes_only_shutdown_fields
pub fn request_digest(desired: &DynamicObject) -> Result<String, WireValueError> {
    let mut specification = desired.data["spec"].clone();
    if let Some(specification) = specification.as_object_mut() {
        specification.remove("shutdownTime");
        specification.remove("shutdownPolicy");
    }
    provider_request_digest(&(desired.annotations(), specification))
}

// formal: blocked — Send the existing checked single-dispatch Kubernetes request once. | Kube client and non-replayable request extension | Keep build errors outside the provider response and send the original request. | native_allocation_dispatch::post_replays_only_proved_unsent_and_never_resends_after_an_unknown_result
pub async fn raw_create_once<K>(
    api: &Api<K>,
    desired: &K,
) -> Result<kube::Result<K>, WireValueError>
where
    K: kube::Resource + Clone + serde::Serialize + serde::de::DeserializeOwned,
{
    Ok(api
        .clone()
        .into_client()
        .request(single_create_request(api, desired)?)
        .await)
}

pub enum ProviderPost {
    Applied(DynamicObject),
    Refused(kube::Error),
    Exhausted(kube::Error),
    ReadOriginal,
}

// formal: blocked — Carry out the checked provider strategy for the original admitted Create. | Kube send and typed provider classification | Repeat only a proved unsent request and return the checked disposition to the original journal owner. | native_allocation_dispatch::post_replays_only_proved_unsent_and_never_resends_after_an_unknown_result
pub async fn send_admitted_post(
    api: &Api<DynamicObject>,
    desired: &DynamicObject,
    classify: impl Fn(&kube::Result<DynamicObject>) -> CreateDisposition,
    observe_failure: impl Fn(&kube::Error),
) -> Result<ProviderPost, WireValueError> {
    let mut attempt = 1;
    loop {
        let result = raw_create_once(api, desired).await?;
        let disposition = classify(&result);
        let error = match result {
            Ok(object) => return Ok(ProviderPost::Applied(object)),
            Err(error) => error,
        };
        match allocation_create_action(disposition, attempt, CREATE_ATTEMPT_LIMIT) {
            AllocationCreateAction::Repeat { next_attempt } => {
                observe_failure(&error);
                attempt = next_attempt;
            }
            AllocationCreateAction::Settle => {
                return Ok(if allocation_terminal_refused(disposition) {
                    ProviderPost::Refused(error)
                } else {
                    ProviderPost::Exhausted(error)
                });
            }
            AllocationCreateAction::Keep => return Ok(ProviderPost::ReadOriginal),
        }
    }
}

// formal: blocked — Observe the original named provider object without sending any replacement. | Kube named GET | Preserve the exact provider error or the existing unconfirmed result. | native_allocation_dispatch::readback_reads_only_the_original_name
pub async fn read_original_post<E>(
    api: &Api<DynamicObject>,
    name: &str,
    api_error: impl FnOnce(kube::Error) -> E,
    unavailable: impl FnOnce(&str) -> E,
) -> Result<DynamicObject, E> {
    api.get_opt(name)
        .await
        .map_err(api_error)?
        .ok_or_else(|| unavailable("original Create POST remains unconfirmed"))
}

// formal: blocked — Qualify actual provider metadata against the original retained POST. | Kubernetes metadata and caller’s typed marker | Match name and namespace before computing the marker, then carry only a nonempty UID and nonzero resource version. | native_allocation_dispatch::provider_observation_preserves_original_identity
pub fn observe_provider_post<E>(
    actual: &DynamicObject,
    name: &str,
    namespace: &str,
    marker: impl FnOnce() -> Result<String, E>,
    rejected: impl Fn(&str) -> E,
) -> Result<AllocationObject, E> {
    let wrong = || rejected("provider object does not match the admitted Create POST");
    if !allocation_observed_identity_matches(
        &actual.name_any(),
        actual.metadata.namespace.as_deref(),
        name,
        namespace,
    ) || !allocation_observed_marker_matches(
        actual
            .annotations()
            .get(DISPATCH_ANNOTATION)
            .map(String::as_str),
        &marker()?,
    ) {
        return Err(wrong());
    }
    let uid = allocation_observed_uid(actual.metadata.uid.as_deref()).ok_or_else(wrong)?;
    let resource_version =
        allocation_observed_resource_version(actual.metadata.resource_version.as_deref())
            .ok_or_else(wrong)?;
    Ok(AllocationObject {
        uid: uid.to_owned(),
        resource_version: resource_version.to_owned(),
    })
}

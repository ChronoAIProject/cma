//! Send a numbered Create POST at most once and recover its original UID.
use cma_sandbox_adapter::{
    allocation_dispatch_policy::allocation_observed_uid_matches,
    native_allocation_dispatch::{
        observe_provider_post, raw_create_once, read_original_post,
        request_digest as native_request_digest, send_admitted_post, ProviderPost,
    },
    CreatePolicy,
};
use kube::{api::DynamicObject, Api, ResourceExt};

use super::{api_error, create_outcome, observe_receiver_dependency, rejected, unavailable};
use crate::create_allocation::{
    AllocationObject, AllocationPost, AllocationResource, AllocationSend, ALLOCATION_DISPATCH,
};
use crate::HomeVolumeScope;
use crate::{AdapterError, Result};

pub(super) use cma_sandbox_adapter::native_allocation_dispatch::DISPATCH_ANNOTATION;

// formal: blocked — Capture the original named provider request under the scoped allocation. | Layer 3 task-local authority and Kubernetes metadata | Bind the exact namespace, resource, name and original request digest. | allocation_dispatch::tests::unanswered_post_is_observed_without_sending_a_second_post
pub(super) fn recorded_post(
    sandbox_id: &str,
    generation: u64,
    scope: &HomeVolumeScope,
    resource: AllocationResource,
    desired: &DynamicObject,
) -> Result<Option<AllocationPost>> {
    let Ok(dispatch) = ALLOCATION_DISPATCH.try_with(std::sync::Arc::clone) else {
        return Ok(None);
    };
    let name = desired.name_any();
    let namespace = desired
        .namespace()
        .ok_or_else(|| rejected("Create provider namespace is absent"))?;
    Ok(Some(AllocationPost {
        allocation: dispatch.allocation(sandbox_id, generation)?,
        scope: scope.clone(),
        namespace,
        resource,
        name,
        request_digest: request_digest(desired)?,
    }))
}

// formal: blocked — Forward the original provider object to the canonical request digest. | Serde, kube and Wire digest | Pass the same annotations and provider spec with only the existing shutdown fields removed. | allocation_dispatch::tests::unanswered_post_is_observed_without_sending_a_second_post
pub(super) fn request_digest(desired: &DynamicObject) -> Result<String> {
    native_request_digest(desired).map_err(Into::into)
}

/// The configured Kubernetes clients must never transparently resend this request.
#[cfg(test)]
pub(super) use cma_sandbox_adapter::native_connection_retry::SingleCreateDispatch;

/// Build the request before consuming a durable send right.
// formal: blocked — Build the existing nonreplayable provider request. | Kube POST construction | Preserve the request and exact error before issuing a send. | allocation_dispatch::tests::unanswered_post_is_observed_without_sending_a_second_post
pub(crate) fn single_create_request<K>(api: &Api<K>, desired: &K) -> Result<http::Request<Vec<u8>>>
where
    K: kube::Resource + Clone + serde::Serialize + serde::de::DeserializeOwned,
{
    cma_sandbox_adapter::connection::single_create_request(api, desired).map_err(Into::into)
}

// formal: blocked — Enact the original single provider send. | Kube request and response | Preserve request-construction and provider errors independently. | allocation_dispatch::tests::unanswered_post_is_observed_without_sending_a_second_post
pub(super) async fn send_once<K>(api: &Api<K>, desired: &K) -> Result<kube::Result<K>>
where
    K: kube::Resource + Clone + serde::Serialize + serde::de::DeserializeOwned,
{
    raw_create_once(api, desired).await.map_err(Into::into)
}

// formal: blocked — Preserve the durable journal gate and settle only the original observed POST. | Layer 3 task-local authority and journal effects | Begin under the original allocation, preserve the three journal outcomes, verify the object and bind the optional recorded UID before settlement. | allocation_dispatch::tests::unanswered_post_is_observed_without_sending_a_second_post
pub(super) async fn create(
    api: &Api<DynamicObject>,
    desired: &DynamicObject,
    post: AllocationPost,
    verify: impl FnOnce(&DynamicObject, &DynamicObject) -> Result<()>,
) -> Result<DynamicObject> {
    let dispatch = ALLOCATION_DISPATCH
        .try_with(std::sync::Arc::clone)
        .map_err(|_| rejected("numbered Create provider dispatch has no journal"))?;
    let mut desired = desired.clone();
    let marker = post.marker()?;
    desired
        .annotations_mut()
        .insert(DISPATCH_ANNOTATION.into(), marker);

    let permission = dispatch.journal.begin_post(&post).await?;
    let (actual, expected_uid) = match permission {
        AllocationSend::Closed => return Err(rejected("Create provider dispatch is closed")),
        AllocationSend::Refused => return Err(rejected(AdapterError::CREATE_DISPATCH_REFUSED)),
        AllocationSend::Observe(expected) => {
            let object = read_post(api, &post.name).await?;
            (object, expected.map(|expected| expected.uid))
        }
        AllocationSend::Send => {
            let provider = send_admitted_post(
                api,
                &desired,
                |result| create_outcome::outcome(CreatePolicy::Allocation, result),
                observe_receiver_dependency,
            )
            .await?;
            let object = match provider {
                ProviderPost::Applied(object) => object,
                ProviderPost::Refused(error) => {
                    dispatch.journal.refuse_post(&post).await?;
                    return Err(api_error(error));
                }
                ProviderPost::Exhausted(error) => {
                    dispatch.journal.refuse_post(&post).await?;
                    observe_receiver_dependency(&error);
                    return Err(rejected(AdapterError::CREATE_DISPATCH_EXHAUSTED));
                }
                ProviderPost::ReadOriginal => read_post(api, &post.name).await?,
            };
            (object, None)
        }
    };
    verify(&actual, &desired)?;
    let observed = observe(&post, &actual)?;
    if !allocation_observed_uid_matches(expected_uid.as_deref(), &observed.uid) {
        return Err(rejected("Create provider allocation UID changed"));
    }
    dispatch.journal.observe_post(&post, &observed).await?;
    Ok(actual)
}

// formal: blocked — Match the provider object to the typed original POST. | Layer 3 marker digest and Kube metadata | Recompute the same marker lazily after name and namespace admission. | allocation_dispatch::tests::unanswered_post_is_observed_without_sending_a_second_post
pub(super) fn observe(post: &AllocationPost, actual: &DynamicObject) -> Result<AllocationObject> {
    observe_provider_post(
        actual,
        &post.name,
        &post.namespace,
        || post.marker(),
        rejected,
    )
}

// formal: blocked — Read the exact original provider POST and preserve typed refusal. | Kube named GET and Layer 3 errors | The provider read never creates a replacement. | allocation_dispatch::tests::unanswered_post_is_observed_without_sending_a_second_post
async fn read_post(api: &Api<DynamicObject>, name: &str) -> Result<DynamicObject> {
    read_original_post(api, name, api_error, unavailable).await
}

#[cfg(test)]
#[path = "allocation_dispatch/tests.rs"]
mod tests;

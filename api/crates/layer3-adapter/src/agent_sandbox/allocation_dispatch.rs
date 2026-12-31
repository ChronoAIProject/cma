//! Send a numbered Create POST at most once and recover its original UID.
use cma_sandbox_adapter::{
    allocation_create_action, AllocationCreateAction, CreateDisposition, CreatePolicy,
};
use kube::{
    api::{DynamicObject, PostParams},
    Api, ResourceExt,
};

use super::{api_error, create_outcome, observe_receiver_dependency, rejected, unavailable};
use crate::create_allocation::{
    AllocationObject, AllocationPost, AllocationResource, AllocationSend, ALLOCATION_DISPATCH,
};
use crate::HomeVolumeScope;
use crate::{AdapterError, Result};

pub(super) const DISPATCH_ANNOTATION: &str = "cma/create-allocation-dispatch";
const CREATE_ATTEMPT_LIMIT: u8 = 3;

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

pub(super) fn request_digest(desired: &DynamicObject) -> Result<String> {
    let mut specification = desired.data["spec"].clone();
    if let Some(specification) = specification.as_object_mut() {
        specification.remove("shutdownTime");
        specification.remove("shutdownPolicy");
    }
    crate::provider_request_digest(&(desired.annotations(), specification))
}

/// The configured Kubernetes clients must never transparently resend this request.
pub(super) use cma_sandbox_adapter::native_connection_retry::SingleCreateDispatch;

/// Build the request before consuming a durable send right.
pub(crate) fn single_create_request<K>(api: &Api<K>, desired: &K) -> Result<http::Request<Vec<u8>>>
where
    K: kube::Resource + Clone + serde::Serialize + serde::de::DeserializeOwned,
{
    let body =
        serde_json::to_vec(desired).map_err(|_| rejected("invalid Create provider request"))?;
    let mut request = kube::core::Request::new(api.resource_url())
        .create(&PostParams::default(), body)
        .map_err(|_| rejected("invalid Create provider POST"))?;
    request.extensions_mut().insert("create");
    request.extensions_mut().insert(SingleCreateDispatch);
    Ok(request)
}

pub(super) async fn send_once<K>(api: &Api<K>, desired: &K) -> Result<kube::Result<K>>
where
    K: kube::Resource + Clone + serde::Serialize + serde::de::DeserializeOwned,
{
    Ok(api
        .clone()
        .into_client()
        .request(single_create_request(api, desired)?)
        .await)
}

// formal: core — Dispatch under one admitted right and enact the retry or settlement decision. | cma_sandbox_adapter::allocation_create_action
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
            let mut attempt = 1;
            let object = loop {
                let result = send_once(api, &desired).await?;
                let disposition = create_outcome::outcome(CreatePolicy::Allocation, &result);
                let error = match result {
                    Ok(object) => break object,
                    Err(error) => error,
                };
                match allocation_create_action(disposition, attempt, CREATE_ATTEMPT_LIMIT) {
                    AllocationCreateAction::Repeat { next_attempt } => {
                        observe_receiver_dependency(&error);
                        attempt = next_attempt;
                    }
                    AllocationCreateAction::Settle => {
                        // Close the exact right. Rollback still checks provider absence.
                        dispatch.journal.refuse_post(&post).await?;
                        if disposition == CreateDisposition::Refused {
                            return Err(api_error(error));
                        }
                        observe_receiver_dependency(&error);
                        return Err(rejected(AdapterError::CREATE_DISPATCH_EXHAUSTED));
                    }
                    AllocationCreateAction::Keep => break read_post(api, &post.name).await?,
                }
            };
            (object, None)
        }
    };
    verify(&actual, &desired)?;
    let observed = observe(&post, &actual)?;
    if expected_uid.is_some_and(|uid| uid != observed.uid) {
        return Err(rejected("Create provider allocation UID changed"));
    }
    dispatch.journal.observe_post(&post, &observed).await?;
    Ok(actual)
}

pub(super) fn observe(post: &AllocationPost, actual: &DynamicObject) -> Result<AllocationObject> {
    let wrong = || rejected("provider object does not match the admitted Create POST");
    if actual.name_any() != post.name
        || actual.namespace().as_deref() != Some(post.namespace.as_str())
        || actual.annotations().get(DISPATCH_ANNOTATION) != Some(&post.marker()?)
    {
        return Err(wrong());
    }
    let uid = actual
        .uid()
        .filter(|uid| !uid.is_empty())
        .ok_or_else(wrong)?;
    let resource_version = actual
        .resource_version()
        .filter(|version| !version.is_empty() && version != "0")
        .ok_or_else(wrong)?;
    Ok(AllocationObject {
        uid,
        resource_version,
    })
}

async fn read_post(api: &Api<DynamicObject>, name: &str) -> Result<DynamicObject> {
    api.get_opt(name)
        .await
        .map_err(api_error)?
        .ok_or_else(|| unavailable("original Create POST remains unconfirmed"))
}

#[cfg(test)]
mod tests;

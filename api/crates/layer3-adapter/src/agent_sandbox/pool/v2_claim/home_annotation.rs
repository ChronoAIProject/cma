use kube::api::{DynamicObject, Patch, PatchParams};
use kube::{Api, ResourceExt};
use serde_json::json;

use crate::AdapterError;

use super::{
    api_error, rejected, unavailable, NativePoolHomeOrigin, Result, NATIVE_HOME_ANNOTATION,
};

pub(super) fn home_authority_conflict(detail: &str) -> AdapterError {
    AdapterError::OperationIdentityConflict(detail.to_owned())
}

pub(super) fn decode_home_origin(
    encoded: &str,
    expected: &NativePoolHomeOrigin,
) -> Result<NativePoolHomeOrigin> {
    let origin: NativePoolHomeOrigin =
        serde_json::from_str(encoded).map_err(|_| rejected("invalid native v2 Home origin"))?;
    if origin.claim.request != expected.claim.request
        || origin.claim.uid != expected.claim.uid
        || origin.claim.name != expected.claim.name
        || origin.claim.sandbox_name != expected.claim.sandbox_name
        || origin.sandbox_uid != expected.sandbox_uid
        || origin.pvc_uid != expected.pvc_uid
    {
        return Err(home_authority_conflict(
            "native v2 Home origin names a different allocation",
        ));
    }
    if origin.claim.resource_version.is_empty() {
        return Err(rejected(
            "native v2 Home origin has no Claim resourceVersion",
        ));
    }
    Ok(origin)
}

pub(super) enum HomeAnnotationTarget {
    Claim,
    Sandbox,
}

/// On an upstream status write, refresh the same object and recheck its
/// authority before using the new resourceVersion.
pub(super) async fn patch_home_origin(
    api: &Api<DynamicObject>,
    mut current: DynamicObject,
    encoded: &str,
    origin: &NativePoolHomeOrigin,
    target: HomeAnnotationTarget,
    verify: impl Fn(&DynamicObject) -> Result<()>,
) -> Result<DynamicObject> {
    let mut retries_left = 2;
    let name = current.name_any();
    let uid = current
        .uid()
        .ok_or_else(|| rejected("native v2 object UID missing"))?;
    let revalidate = |object: &DynamicObject| {
        if object.name_any() != name || object.uid().as_deref() != Some(uid.as_str()) {
            return Err(home_authority_conflict(
                "native v2 Home annotation object changed",
            ));
        }
        if object.metadata.deletion_timestamp.is_some() {
            return Err(unavailable(
                "native v2 Home annotation object is terminating",
            ));
        }
        verify(object)
    };

    loop {
        revalidate(&current)?;
        match current.annotations().get(NATIVE_HOME_ANNOTATION) {
            Some(published) if published == encoded => return Ok(current),
            Some(published) => {
                // Claim resourceVersion is a snapshot watermark. The verified
                // allocation identities must agree before either value is used.
                decode_home_origin(published, origin)?;
                if matches!(target, HomeAnnotationTarget::Claim) {
                    return Ok(current);
                }
            }
            None => {}
        }
        let resource_version = current
            .resource_version()
            .filter(|value| !value.is_empty())
            .ok_or_else(|| rejected("native v2 object resourceVersion missing"))?;
        let result = api
            .patch(
                &name,
                &PatchParams::default(),
                &Patch::Merge(json!({
                    "metadata": {
                        "uid": &uid,
                        "resourceVersion": resource_version,
                        "annotations": { NATIVE_HOME_ANNOTATION: encoded }
                    }
                })),
            )
            .await;
        match result {
            Ok(updated) => {
                revalidate(&updated)?;
                if updated
                    .annotations()
                    .get(NATIVE_HOME_ANNOTATION)
                    .map(String::as_str)
                    != Some(encoded)
                {
                    return Err(unavailable(
                        "native v2 Home annotation is not visible after patch",
                    ));
                }
                return Ok(updated);
            }
            Err(kube::Error::Api(ref response))
                if response.code == 409 && response.reason == "Conflict" && retries_left > 0 =>
            {
                retries_left -= 1;
                current = api.get(&name).await.map_err(api_error)?;
            }
            Err(error) => return Err(api_error(error)),
        }
    }
}

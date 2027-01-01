//! Publish the original native v2 Home recovery evidence.

use kube::{
    api::{DynamicObject, Patch, PatchParams},
    Api, ResourceExt,
};
use serde_json::json;

use super::{
    home_annotation_patch_policy::{
        home_annotation_action, home_annotation_metadata_conflicts,
        home_annotation_metadata_matches, home_annotation_object_matches,
        home_annotation_retry_conflict, home_annotation_visible, HomeAnnotationAction,
    },
    NATIVE_HOME_ANNOTATION, OWNER_LABEL,
};

pub const SANDBOX_ANNOTATION: &str = "cma/sandbox";
pub const RUNTIME_GENERATION_ANNOTATION: &str = "cma/runtime-generation";

#[derive(Clone, Copy)]
pub enum HomeAnnotationTarget<'a> {
    Claim,
    Sandbox { deployment: &'a str },
}

// formal: blocked — Compare the observed Sandbox metadata with the original deployment and runtime identity. | Kubernetes labels and annotations | Carry all three optional raw values to the checked equality rule. | native_home_annotation_patch::sandbox_identity_uses_the_original_three_metadata_fields
pub fn sandbox_identity_present(
    object: &DynamicObject,
    deployment: &str,
    sandbox_id: &str,
    generation: &str,
) -> bool {
    home_annotation_metadata_matches(
        object.labels().get(OWNER_LABEL).map(String::as_str),
        object
            .annotations()
            .get(SANDBOX_ANNOTATION)
            .map(String::as_str),
        object
            .annotations()
            .get(RUNTIME_GENERATION_ANNOTATION)
            .map(String::as_str),
        deployment,
        sandbox_id,
        generation,
    )
}

/// On an upstream status write, refresh the same object and recheck its
/// authority before using the new resourceVersion.
// formal: blocked — Publish the original typed Home annotation under the current recorded object identity. | Kubernetes named PATCH and GET and original typed validation callbacks | On exact Conflict, reacquire and verify the original UID before a bounded retry. Retain the exact positive observation and provider error order. | native_home_annotation_patch::claim_patch_rechecks_the_original_identity_after_conflict
pub async fn patch_home_origin<E>(
    api: &Api<DynamicObject>,
    mut current: DynamicObject,
    encoded: &str,
    sandbox_id: &str,
    generation: &str,
    target: HomeAnnotationTarget<'_>,
    validate_published: impl Fn(&str) -> Result<(), E>,
    verify: impl Fn(&DynamicObject) -> Result<(), E>,
    api_error: impl Fn(kube::Error) -> E,
    rejected: impl Fn(&str) -> E,
    unavailable: impl Fn(&str) -> E,
    identity_conflict: impl Fn(&str) -> E,
) -> Result<DynamicObject, E> {
    let mut retries_left = 2;
    let name = current.name_any();
    let uid = current
        .uid()
        .ok_or_else(|| rejected("native v2 object UID missing"))?;
    let revalidate = |object: &DynamicObject| {
        if !home_annotation_object_matches(
            &object.name_any(),
            object.metadata.uid.as_deref(),
            &name,
            &uid,
        ) {
            return Err(identity_conflict(
                "native v2 Home annotation object changed",
            ));
        }
        if object.metadata.deletion_timestamp.is_some() {
            return Err(unavailable(
                "native v2 Home annotation object is terminating",
            ));
        }
        if let HomeAnnotationTarget::Sandbox { deployment } = target {
            if home_annotation_metadata_conflicts(
                object.labels().get(OWNER_LABEL).map(String::as_str),
                object
                    .annotations()
                    .get(SANDBOX_ANNOTATION)
                    .map(String::as_str),
                object
                    .annotations()
                    .get(RUNTIME_GENERATION_ANNOTATION)
                    .map(String::as_str),
                deployment,
                sandbox_id,
                generation,
            ) {
                return Err(identity_conflict(
                    "native v2 Sandbox carries conflicting runtime identity metadata",
                ));
            }
        }
        verify(object)
    };

    let sandbox = matches!(target, HomeAnnotationTarget::Sandbox { .. });
    let identity_present = |object: &DynamicObject| match target {
        HomeAnnotationTarget::Claim => false,
        HomeAnnotationTarget::Sandbox { deployment } => {
            sandbox_identity_present(object, deployment, sandbox_id, generation)
        }
    };
    loop {
        revalidate(&current)?;
        match home_annotation_action(
            current
                .annotations()
                .get(NATIVE_HOME_ANNOTATION)
                .map(String::as_str),
            encoded,
            sandbox,
            identity_present(&current),
        ) {
            HomeAnnotationAction::Reuse => return Ok(current),
            HomeAnnotationAction::ValidateThenReuse(published) => {
                // Claim resourceVersion is a snapshot watermark. The verified
                // allocation identities must agree before either value is used.
                validate_published(published)?;
                return Ok(current);
            }
            HomeAnnotationAction::ValidateThenPatch(published) => validate_published(published)?,
            HomeAnnotationAction::Patch => {}
        }
        let resource_version = current
            .resource_version()
            .filter(|value| !value.is_empty())
            .ok_or_else(|| rejected("native v2 object resourceVersion missing"))?;
        let patch_body = match target {
            HomeAnnotationTarget::Claim => json!({
                "metadata": {
                    "uid": &uid,
                    "resourceVersion": resource_version,
                    "annotations": { NATIVE_HOME_ANNOTATION: encoded }
                }
            }),
            HomeAnnotationTarget::Sandbox { deployment } => json!({
                "metadata": {
                    "uid": &uid,
                    "resourceVersion": resource_version,
                    "labels": { OWNER_LABEL: deployment },
                    "annotations": {
                        NATIVE_HOME_ANNOTATION: encoded,
                        SANDBOX_ANNOTATION: sandbox_id,
                        RUNTIME_GENERATION_ANNOTATION: &generation,
                    }
                }
            }),
        };
        let result = api
            .patch(&name, &PatchParams::default(), &Patch::Merge(patch_body))
            .await;
        match result {
            Ok(updated) => {
                revalidate(&updated)?;
                if !home_annotation_visible(
                    updated
                        .annotations()
                        .get(NATIVE_HOME_ANNOTATION)
                        .map(String::as_str),
                    encoded,
                    sandbox,
                    identity_present(&updated),
                ) {
                    return Err(unavailable(
                        "native v2 Home annotation is not visible after patch",
                    ));
                }
                return Ok(updated);
            }
            Err(kube::Error::Api(ref response))
                if home_annotation_retry_conflict(
                    response.code,
                    &response.reason,
                    retries_left,
                ) =>
            {
                retries_left -= 1;
                current = api.get(&name).await.map_err(&api_error)?;
            }
            Err(error) => return Err(api_error(error)),
        }
    }
}

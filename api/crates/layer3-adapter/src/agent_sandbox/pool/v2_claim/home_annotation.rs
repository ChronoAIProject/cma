use std::time::Duration;

use futures_util::StreamExt;
use k8s_openapi::api::core::v1::PersistentVolumeClaim;
use kube::api::{DynamicObject, Patch, PatchParams, WatchEvent, WatchParams};
use kube::{Api, ResourceExt};
use serde_json::json;

use crate::AdapterError;

use super::super::super::watch_read;
use super::super::OWNER_LABEL;
use super::{
    api_error, rejected, unavailable, NativePoolHomeOrigin, Result, NATIVE_HOME_ANNOTATION,
};

pub(super) const SANDBOX_ANNOTATION: &str = "cma/sandbox";
pub(super) const RUNTIME_GENERATION_ANNOTATION: &str = "cma/runtime-generation";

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

#[derive(Clone, Copy)]
pub(super) enum HomeAnnotationTarget<'a> {
    Claim,
    Sandbox { deployment: &'a str },
}

pub(super) fn sandbox_identity_present(
    object: &DynamicObject,
    deployment: &str,
    sandbox_id: &str,
    generation: &str,
) -> bool {
    object.labels().get(OWNER_LABEL).map(String::as_str) == Some(deployment)
        && object
            .annotations()
            .get(SANDBOX_ANNOTATION)
            .map(String::as_str)
            == Some(sandbox_id)
        && object
            .annotations()
            .get(RUNTIME_GENERATION_ANNOTATION)
            .map(String::as_str)
            == Some(generation)
}

fn check_sandbox_identity_conflicts(
    object: &DynamicObject,
    deployment: &str,
    sandbox_id: &str,
    generation: &str,
) -> Result<()> {
    if object
        .labels()
        .get(OWNER_LABEL)
        .is_some_and(|v| v != deployment)
        || object
            .annotations()
            .get(SANDBOX_ANNOTATION)
            .is_some_and(|v| v != sandbox_id)
        || object
            .annotations()
            .get(RUNTIME_GENERATION_ANNOTATION)
            .is_some_and(|v| v != generation)
    {
        return Err(home_authority_conflict(
            "native v2 Sandbox carries conflicting runtime identity metadata",
        ));
    }
    Ok(())
}

/// On an upstream status write, refresh the same object and recheck its
/// authority before using the new resourceVersion.
pub(super) async fn patch_home_origin(
    api: &Api<DynamicObject>,
    mut current: DynamicObject,
    encoded: &str,
    origin: &NativePoolHomeOrigin,
    target: HomeAnnotationTarget<'_>,
    use_watch: bool,
    verify: impl Fn(&DynamicObject) -> Result<()>,
) -> Result<DynamicObject> {
    let mut retries_left = 2;
    let name = current.name_any();
    let uid = current
        .uid()
        .ok_or_else(|| rejected("native v2 object UID missing"))?;
    let sandbox_id = origin.claim.request.home.sandbox_id.as_str();
    let generation = origin.claim.request.runtime_generation.to_string();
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
        if let HomeAnnotationTarget::Sandbox { deployment } = target {
            check_sandbox_identity_conflicts(object, deployment, sandbox_id, &generation)?;
        }
        verify(object)
    };

    loop {
        revalidate(&current)?;
        match current.annotations().get(NATIVE_HOME_ANNOTATION) {
            Some(published) if published == encoded => match target {
                HomeAnnotationTarget::Claim => return Ok(current),
                HomeAnnotationTarget::Sandbox { deployment }
                    if sandbox_identity_present(&current, deployment, sandbox_id, &generation) =>
                {
                    return Ok(current);
                }
                HomeAnnotationTarget::Sandbox { .. } => {}
            },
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
                let visible = updated
                    .annotations()
                    .get(NATIVE_HOME_ANNOTATION)
                    .map(String::as_str)
                    == Some(encoded)
                    && match target {
                        HomeAnnotationTarget::Claim => true,
                        HomeAnnotationTarget::Sandbox { deployment } => {
                            sandbox_identity_present(&updated, deployment, sandbox_id, &generation)
                        }
                    };
                if !visible {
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
                current = watch_read::get(api, &name, use_watch)
                    .await
                    .map_err(api_error)?;
            }
            Err(error) => return Err(api_error(error)),
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct WatchMessages {
    pub missing_uid: &'static str,
    pub missing_uid_during_wait: &'static str,
    pub changed_uid: &'static str,
    pub disappeared: &'static str,
    pub timed_out: &'static str,
}

pub(super) const CLAIM_WATCH_MESSAGES: WatchMessages = WatchMessages {
    missing_uid: "native v2 claim UID missing",
    missing_uid_during_wait: "native v2 claim UID missing while waiting for binding",
    changed_uid: "native v2 Claim UID changed while waiting for binding",
    disappeared: "native v2 claim disappeared before binding",
    timed_out: "native v2 claim timed out waiting for Sandbox assignment",
};

pub(super) const MEMBER_WATCH_MESSAGES: WatchMessages = WatchMessages {
    missing_uid: "native v2 Sandbox UID missing",
    missing_uid_during_wait: "native v2 Sandbox UID missing while waiting for readiness",
    changed_uid: "native v2 Sandbox UID changed while waiting for readiness",
    disappeared: "native v2 Sandbox disappeared before ready",
    timed_out: "native v2 Sandbox timed out waiting for readiness",
};

pub(super) async fn watch_object_until<T>(
    api: &Api<DynamicObject>,
    initial: DynamicObject,
    timeout: Duration,
    messages: WatchMessages,
    use_watch: bool,
    check: impl Fn(&DynamicObject) -> Result<Option<T>>,
) -> Result<T> {
    let name = initial.name_any();
    let expected_uid = initial
        .uid()
        .ok_or_else(|| rejected(messages.missing_uid))?;
    let mut last_rv = initial.resource_version().unwrap_or_default();
    let field_selector = format!("metadata.name={name}");
    let timeout_secs = timeout.as_secs().clamp(1, 290) as u32;

    let wait_fut = async {
        loop {
            let wp = WatchParams::default()
                .fields(&field_selector)
                .timeout(timeout_secs);
            match api.watch(&wp, &last_rv).await {
                Ok(stream) => {
                    tokio::pin!(stream);
                    while let Some(item) = stream.next().await {
                        match item {
                            Ok(WatchEvent::Added(obj) | WatchEvent::Modified(obj)) => {
                                verify_binding_uid(&obj, &expected_uid, messages)?;
                                if let Some(rv) = obj.resource_version().filter(|v| !v.is_empty()) {
                                    last_rv = rv;
                                }
                                if let Some(done) = check(&obj)? {
                                    return Ok(done);
                                }
                            }
                            // Re-read by name to distinguish absence from a confirmed replacement.
                            Ok(WatchEvent::Deleted(_)) => break,
                            Ok(WatchEvent::Bookmark(bm)) => {
                                if !bm.metadata.resource_version.is_empty() {
                                    last_rv = bm.metadata.resource_version;
                                }
                            }
                            Ok(WatchEvent::Error(status)) => {
                                if status.code == 410 {
                                    last_rv.clear();
                                }
                                break;
                            }
                            Err(_) => break,
                        }
                    }
                }
                Err(kube::Error::Api(status)) if status.code == 410 => last_rv.clear(),
                Err(_) => {}
            }
            // Single-object reconciliation before re-opening the field-selected Watch.
            let Some(current) = watch_read::get_opt(api, &name, use_watch)
                .await
                .map_err(api_error)?
            else {
                return Err(unavailable(messages.disappeared));
            };
            verify_binding_uid(&current, &expected_uid, messages)?;
            if let Some(rv) = current.resource_version().filter(|v| !v.is_empty()) {
                last_rv = rv;
            }
            if let Some(done) = check(&current)? {
                return Ok(done);
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };

    tokio::time::timeout(timeout, wait_fut)
        .await
        .map_err(|_| unavailable(messages.timed_out))?
}

/// Wait via a single-object field-selected Watch for a cold-claim PVC whose
/// Sandbox CR was bound milliseconds before the operator finished creating its
/// home PVC. Opens the Watch before re-checking `get_opt` so no creation race
/// can be missed and zero `LIST` calls are issued.
pub(super) async fn wait_volume_created(
    api: &Api<PersistentVolumeClaim>,
    name: &str,
    timeout: Duration,
    use_watch_only: bool,
) -> Result<PersistentVolumeClaim> {
    let field_selector = format!("metadata.name={name}");
    let timeout_secs = timeout.as_secs().clamp(1, 60) as u32;
    let wait_fut = async {
        loop {
            let wp = if use_watch_only {
                WatchParams::streaming_lists()
                    .fields(&field_selector)
                    .timeout(timeout_secs)
            } else {
                WatchParams::default()
                    .fields(&field_selector)
                    .timeout(timeout_secs)
            };
            match api.watch(&wp, "").await {
                Ok(stream) => {
                    tokio::pin!(stream);
                    if !use_watch_only {
                        if let Some(pvc) = api.get_opt(name).await.map_err(api_error)? {
                            return Ok(pvc);
                        }
                    }
                    while let Some(item) = stream.next().await {
                        match item {
                            Ok(WatchEvent::Added(pvc) | WatchEvent::Modified(pvc)) => {
                                if pvc.name_any() != name {
                                    return Err(rejected(
                                        "native v2 PVC watch returned unexpected metadata.name",
                                    ));
                                }
                                return Ok(pvc);
                            }
                            Ok(WatchEvent::Bookmark(_)) => {}
                            Ok(WatchEvent::Deleted(_) | WatchEvent::Error(_)) | Err(_) => break,
                        }
                    }
                }
                Err(_) => {
                    if !use_watch_only {
                        if let Some(pvc) = api.get_opt(name).await.map_err(api_error)? {
                            return Ok(pvc);
                        }
                    }
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            }
        }
    };
    tokio::time::timeout(timeout, wait_fut)
        .await
        .map_err(|_| unavailable("native v2 PVC timed out waiting for creation"))?
}

fn verify_binding_uid(
    object: &DynamicObject,
    expected_uid: &str,
    messages: WatchMessages,
) -> Result<()> {
    match object.metadata.uid.as_deref().filter(|uid| !uid.is_empty()) {
        Some(uid) if uid == expected_uid => Ok(()),
        Some(_) => Err(home_authority_conflict(messages.changed_uid)),
        None => Err(rejected(messages.missing_uid_during_wait)),
    }
}

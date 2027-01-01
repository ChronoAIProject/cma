use std::time::Duration;

use k8s_openapi::api::core::v1::PersistentVolumeClaim;
use kube::{api::DynamicObject, Api};

use crate::AdapterError;
use cma_sandbox_adapter::home_annotation_patch_policy::{
    home_annotation_has_claim_version, home_annotation_retains_original_identity,
    HomeAnnotationOriginIdentity,
};

use super::{api_error, rejected, unavailable, NativePoolHomeOrigin, Result};

// formal: no decision — Preserve the original conflict diagnostic in the typed Layer 3 error.
pub(super) fn home_authority_conflict(detail: &str) -> AdapterError {
    AdapterError::OperationIdentityConflict(detail.to_owned())
}

// formal: blocked — Decode the original typed Home origin and keep exact retained authority. | Serde and Layer 3 typed Claim request | Match the full typed request and exact retained fields before admitting the resource version. | v2_claim_tests::claim_and_adopt_once_replays_either_partial_home_annotation
pub(super) fn decode_home_origin(
    encoded: &str,
    expected: &NativePoolHomeOrigin,
) -> Result<NativePoolHomeOrigin> {
    let origin: NativePoolHomeOrigin =
        serde_json::from_str(encoded).map_err(|_| rejected("invalid native v2 Home origin"))?;
    if origin.claim.request != expected.claim.request
        || !home_annotation_retains_original_identity(
            origin_identity(&origin),
            origin_identity(expected),
        )
    {
        return Err(home_authority_conflict(
            "native v2 Home origin names a different allocation",
        ));
    }
    if !home_annotation_has_claim_version(&origin.claim.resource_version) {
        return Err(rejected(
            "native v2 Home origin has no Claim resourceVersion",
        ));
    }
    Ok(origin)
}

// formal: no decision — Borrow the original retained provider identity fields.
fn origin_identity(origin: &NativePoolHomeOrigin) -> HomeAnnotationOriginIdentity<'_> {
    HomeAnnotationOriginIdentity {
        claim_uid: &origin.claim.uid,
        claim_name: &origin.claim.name,
        sandbox_name: origin.claim.sandbox_name.as_deref(),
        sandbox_uid: &origin.sandbox_uid,
        pvc_uid: &origin.pvc_uid,
    }
}

pub(super) use cma_sandbox_adapter::native_home_annotation_patch::{
    sandbox_identity_present, HomeAnnotationTarget,
};

// formal: blocked — Publish the original typed Home evidence under the provider PATCH fence. | Layer 3 origin validation and provider errors | Retain the exact existing decoder and scoped-original resource check on every version. | v2_claim_tests::claim_and_adopt_once_revalidates_and_retries_status_conflicts
pub(super) async fn patch_home_origin(
    api: &Api<DynamicObject>,
    current: DynamicObject,
    encoded: &str,
    origin: &NativePoolHomeOrigin,
    target: HomeAnnotationTarget<'_>,
    verify: impl Fn(&DynamicObject) -> Result<()>,
) -> Result<DynamicObject> {
    cma_sandbox_adapter::native_home_annotation_patch::patch_home_origin(
        api,
        current,
        encoded,
        &origin.claim.request.home.sandbox_id,
        &origin.claim.request.runtime_generation.to_string(),
        target,
        |published| decode_home_origin(published, origin).map(|_| ()),
        verify,
        api_error,
        rejected,
        unavailable,
        home_authority_conflict,
    )
    .await
}

pub(super) use cma_sandbox_adapter::native_home_annotation_watch::{
    WatchMessages, CLAIM_WATCH_MESSAGES, MEMBER_WATCH_MESSAGES,
};

// formal: blocked — Wait for the typed native binding observation on the original target. | Layer 3 binding check and provider error conversion | Carry the original UID-sensitive provider Watch and retained check result. | v2_claim_tests::claim_and_adopt_once_waits_for_cold_fallback_member_ready_and_admits_runtime
pub(super) async fn watch_object_until<T>(
    api: &Api<DynamicObject>,
    initial: DynamicObject,
    timeout: Duration,
    messages: WatchMessages,
    check: impl Fn(&DynamicObject) -> Result<Option<T>>,
) -> Result<T> {
    cma_sandbox_adapter::native_home_annotation_watch::watch_object_until(
        api,
        initial,
        timeout,
        messages,
        check,
        api_error,
        rejected,
        unavailable,
        home_authority_conflict,
    )
    .await
}

// formal: blocked — Wait for the original typed PVC using the configured provider mode. | Kubernetes Watch and Layer 3 provider errors | Keep the same ordinary or watch-only route and precise timeout. | v2_claim_tests::claim_and_adopt_once_waits_for_cold_fallback_member_ready_and_admits_runtime
pub(super) async fn wait_volume_created(
    api: &Api<PersistentVolumeClaim>,
    name: &str,
    timeout: Duration,
    use_watch_only: bool,
) -> Result<PersistentVolumeClaim> {
    cma_sandbox_adapter::native_home_annotation_watch::wait_volume_created(
        api,
        name,
        timeout,
        use_watch_only,
        api_error,
        rejected,
        unavailable,
    )
    .await
}

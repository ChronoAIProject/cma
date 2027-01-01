//! Recover the original provider records before native orphan cleanup.

use std::future::Future;

use k8s_openapi::api::core::v1::PersistentVolumeClaim;
use kube::{
    api::{DynamicObject, Patch, PatchParams},
    Api, ResourceExt,
};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::json;

use super::{
    reconciliation_policy::{reconcile_published_plan, reconcile_value_matches},
    NATIVE_HOME_ANNOTATION,
};

const CLEANUP: &str = "cma/native-cleanup";

// formal: blocked — Read the original Claim and retain the typed plan before cleanup. | Kubernetes GET and PATCH, Serde, typed planning | Match before planning, keep exact merge patch preconditions, and reject unconfirmed readback. | native_reconciliation::only_the_original_claim_can_publish_its_cleanup_plan
pub async fn retain_reclaimed_claim<T, E, Plan>(
    claims: &Api<DynamicObject>,
    name: &str,
    uid: &str,
    parse: impl FnOnce(Option<&str>) -> Result<T, E>,
    plan: impl FnOnce(T) -> Plan,
    api_error: impl Fn(kube::Error) -> E,
    rejected: impl Fn(&str) -> E,
) -> Result<Option<T>, E>
where
    T: Serialize,
    Plan: Future<Output = Result<T, E>>,
{
    let Some(actual) = claims.get_opt(name).await.map_err(&api_error)? else {
        return Ok(None);
    };
    let actual_uid = actual.metadata.uid.as_deref();
    if !reconcile_value_matches(actual_uid, uid) {
        return Err(rejected("orphan claim UID changed"));
    }
    let existing = actual.annotations().get(CLEANUP).map(String::as_str);
    let initial = parse(existing)?;
    let plan = plan(initial).await?;
    let encoded =
        serde_json::to_string(&plan).map_err(|_| rejected("invalid native cleanup record"))?;
    if !reconcile_value_matches(existing, &encoded) {
        let patch = json!({
            "metadata": {
                "uid": actual_uid,
                "resourceVersion": actual.resource_version(),
                "annotations": {CLEANUP: encoded}
            }
        });
        let updated = claims
            .patch(name, &PatchParams::default(), &Patch::Merge(patch))
            .await
            .map_err(&api_error)?;
        if !reconcile_published_plan(
            actual_uid,
            updated.metadata.uid.as_deref(),
            updated.annotations().get(CLEANUP).map(String::as_str),
            &encoded,
        ) {
            return Err(rejected("native cleanup plan was not retained"));
        }
    }
    Ok(Some(plan))
}

// formal: blocked — Recover the original detached Home origin only from the exact retained PVC. | Kubernetes GET and Serde | A missing volume settles, and only the original UID authorizes reading the existing annotation. | native_reconciliation::only_the_original_retained_volume_supplies_home_authority
pub async fn read_legacy_origin<T, E>(
    volumes: &Api<PersistentVolumeClaim>,
    name: &str,
    uid: &str,
    api_error: impl FnOnce(kube::Error) -> E,
    rejected: impl Fn(&str) -> E,
) -> Result<Option<T>, E>
where
    T: DeserializeOwned,
{
    let Some(volume) = volumes.get_opt(name).await.map_err(api_error)? else {
        return Ok(None);
    };
    if !reconcile_value_matches(volume.metadata.uid.as_deref(), uid) {
        return Err(rejected("retained cleanup volume UID changed"));
    }
    let Some(encoded) = volume.annotations().get(NATIVE_HOME_ANNOTATION) else {
        return Ok(None);
    };
    serde_json::from_str(encoded)
        .map(Some)
        .map_err(|_| rejected("invalid native retained home origin"))
}

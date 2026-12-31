//! Recover the recorded home only from its original durable claim authority.

use std::future::Future;

use cma_runtime_wire::agent_sandbox::model::dns_label;
use k8s_openapi::api::core::v1::PersistentVolumeClaim;
use kube::ResourceExt;
use serde::de::DeserializeOwned;

use super::{
    home_recovery_policy::{home_recovery_claim, home_recovery_origin},
    NATIVE_HOME_ANNOTATION,
};

pub struct ClaimFields<'a, R> {
    pub request: &'a R,
    pub name: &'a str,
    pub uid: &'a str,
    pub member: Option<&'a str>,
}

pub enum HomeRecoveryError<E> {
    Rejected(&'static str),
    Authority(E),
}

// formal: blocked — Recover a legacy home only from the original claim request, name and UID. | Kube PVC metadata, Serde and request equality | Check the legacy claim identity before lookup, then use the exact decoded origin before requesting the receipt. Preserve the missing and malformed cases. | native_home_recovery::recovery_matches_the_persisted_origin
pub async fn recover_legacy_home<R, O, T, E>(
    original: ClaimFields<'_, R>,
    desired_name: &str,
    lookup: impl Future<Output = Result<Option<PersistentVolumeClaim>, E>>,
    claim_fields: impl for<'a> FnOnce(&'a O) -> ClaimFields<'a, R>,
    receipt: impl FnOnce(&PersistentVolumeClaim) -> Result<T, E>,
) -> Result<Option<T>, HomeRecoveryError<E>>
where
    R: PartialEq,
    O: DeserializeOwned,
{
    if !home_recovery_claim(original.name, desired_name, dns_label(original.uid)) {
        return Err(HomeRecoveryError::Rejected(
            "native claim receipt is invalid",
        ));
    }
    let Some(volume) = lookup.await.map_err(HomeRecoveryError::Authority)? else {
        return Ok(None);
    };
    let encoded = volume
        .annotations()
        .get(NATIVE_HOME_ANNOTATION)
        .ok_or(HomeRecoveryError::Rejected("native home origin is missing"))?;
    let origin = serde_json::from_str(encoded)
        .map_err(|_| HomeRecoveryError::Rejected("native home origin is invalid"))?;
    let observed = claim_fields(&origin);
    if !home_recovery_origin(
        original.request == observed.request,
        original.name,
        observed.name,
        original.uid,
        observed.uid,
        original.member,
        observed.member,
    ) {
        return Err(HomeRecoveryError::Rejected(
            "native home does not belong to the recorded claim",
        ));
    }
    receipt(&volume)
        .map(Some)
        .map_err(HomeRecoveryError::Authority)
}

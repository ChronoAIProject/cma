//! Claim, member and PVC precedence during native VCT recovery.

use k8s_openapi::api::core::v1::PersistentVolumeClaim;
use kube::{api::DynamicObject, ResourceExt};
use serde::de::DeserializeOwned;

use super::{
    native_vct_recovery_policy::{
        native_recovery_attachment, native_recovery_claim_name, native_recovery_live,
        native_recovery_origin, native_recovery_spec, native_recovery_uid, MemberSpecError,
    },
    recovery::ClaimFields,
    NATIVE_HOME_ANNOTATION,
};

pub enum NativeRecoveryError<E> {
    Provider(kube::Error),
    Rejected(&'static str),
    Authority(E),
}

type Result<T, E> = std::result::Result<T, NativeRecoveryError<E>>;

// formal: blocked — Match the real desired Claim name before permitting the read. | Kube DynamicObject | Compare the retained name to the original provider name. | native_vct_recovery::vct_requires_live_original_claim_and_exact_origin
pub fn native_recovery_claim<E>(original_name: &str, desired: &DynamicObject) -> Result<(), E> {
    if !native_recovery_claim_name(original_name, &desired.name_any()) {
        return Err(NativeRecoveryError::Rejected(
            "native claim receipt is invalid",
        ));
    }
    Ok(())
}

// formal: blocked — Resolve the exact original native origin from a live verified Claim. | Kube metadata and Serde JSON | Keep the Claim verification before the UID check, then decode the original annotation and compare its request, UID and optional member. | native_vct_recovery::vct_requires_live_original_claim_and_exact_origin
pub fn recovery_origin<R, O, E>(
    original: ClaimFields<'_, R>,
    claim: Option<DynamicObject>,
    verify: impl FnOnce(&DynamicObject) -> std::result::Result<(), E>,
    fields: impl for<'a> FnOnce(&'a O) -> ClaimFields<'a, R>,
) -> Result<Option<O>, E>
where
    R: PartialEq,
    O: DeserializeOwned,
{
    let Some(claim) = native_recovery_live(claim.map(|claim| {
        let deleting = claim.metadata.deletion_timestamp.is_some();
        (claim, deleting)
    })) else {
        return Ok(None);
    };
    verify(&claim).map_err(NativeRecoveryError::Authority)?;
    if !native_recovery_uid(claim.metadata.uid.as_deref(), original.uid) {
        return Err(NativeRecoveryError::Rejected("native claim UID changed"));
    }
    let Some(encoded) = claim.annotations().get(NATIVE_HOME_ANNOTATION) else {
        return Ok(None);
    };
    let origin = serde_json::from_str(encoded)
        .map_err(|_| NativeRecoveryError::Rejected("invalid native VCT authority"))?;
    let observed = fields(&origin);
    if !native_recovery_origin(
        observed.request == original.request,
        observed.uid,
        original.uid,
        observed.member,
        original.member,
    ) {
        return Err(NativeRecoveryError::Rejected(
            "native home belongs to another claim",
        ));
    }
    Ok(Some(origin))
}

// formal: blocked — Consume the member before its PVC and keep typed drift behind an exact attachment. | Kube reads and existing member and attachment validators | Keep absence and deletion ahead of the next observation. Use the original spec outcome and actual attachment result. | native_vct_recovery::vct_member_and_volume_errors_precede_drift
pub fn recovered_native_attachment<T, E>(
    member: std::result::Result<Option<DynamicObject>, kube::Error>,
    volume: std::result::Result<Option<PersistentVolumeClaim>, E>,
    validate_member: impl FnOnce(
        &DynamicObject,
    ) -> std::result::Result<
        std::result::Result<bool, MemberSpecError<E>>,
        E,
    >,
    attachment: impl FnOnce(&PersistentVolumeClaim) -> std::result::Result<T, E>,
    drift: E,
) -> Result<Option<T>, E> {
    let observed = member.map_err(NativeRecoveryError::Provider)?;
    let Some(member) = native_recovery_live(observed.map(|item| {
        let deleting = item.metadata.deletion_timestamp.is_some();
        (item, deleting)
    })) else {
        return Ok(None);
    };
    let evidence = validate_member(&member).map_err(NativeRecoveryError::Authority)?;
    let Some(drifted) = native_recovery_spec(evidence).map_err(NativeRecoveryError::Authority)?
    else {
        return Ok(None);
    };
    let observed = volume.map_err(NativeRecoveryError::Authority)?;
    let Some(volume) = native_recovery_live(observed.map(|item| {
        let deleting = item.metadata.deletion_timestamp.is_some();
        (item, deleting)
    })) else {
        return Ok(None);
    };
    native_recovery_attachment(drifted, attachment(&volume), drift)
        .map(Some)
        .map_err(NativeRecoveryError::Authority)
}

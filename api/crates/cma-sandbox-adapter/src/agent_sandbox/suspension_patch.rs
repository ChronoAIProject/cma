//! Apply the already qualified Sandbox suspension update and check its readback.
use kube::{
    api::{DynamicObject, Patch, PatchParams},
    Api, ResourceExt,
};
use serde_json::{json, Value};

use super::suspension_policy::{
    prepared_suspend_conflict, suspend_observed_mode, suspension_patch_uid_matches,
    SuspendObservedMode,
};

#[derive(Debug)]
pub enum SuspensionPatchError {
    Provider(kube::Error),
    UidChanged,
}

impl SuspensionPatchError {
    // formal: blocked — Route only a prepared-write API conflict to live requalification. | Kubernetes error response | Pass the exact optional provider status to the rule. | native_suspend_handoff::suspension_patch_checks_uid_and_limits_conflict_fallback
    pub fn prepared_conflict(&self) -> bool {
        let status = match self {
            Self::Provider(kube::Error::Api(response)) => Some(response.code),
            Self::Provider(_) | Self::UidChanged => None,
        };
        prepared_suspend_conflict(status)
    }
}

// formal: blocked — Apply the exact suspension patch and check the observed UID. | Kubernetes PATCH and typed provider errors | Preserve the raw provider error and require the original UID on success. | native_suspend_handoff::suspension_patch_checks_uid_and_limits_conflict_fallback
pub async fn patch_suspended_member(
    sandboxes: &Api<DynamicObject>,
    name: &str,
    actual: &DynamicObject,
    patch: Value,
) -> Result<DynamicObject, SuspensionPatchError> {
    let updated = sandboxes
        .patch(name, &PatchParams::default(), &Patch::Merge(patch))
        .await
        .map_err(SuspensionPatchError::Provider)?;
    if !suspension_patch_uid_matches(
        updated.metadata.uid.as_deref(),
        actual.metadata.uid.as_deref(),
    ) {
        return Err(SuspensionPatchError::UidChanged);
    }
    Ok(updated)
}

// formal: blocked — Plan the ordinary suspension patch for the exact observed member. | Kubernetes JSON mode and Layer 3 spec and version callbacks | Keep the original spec comparison and request a version only when Running requires a patch. | native_suspend_handoff::ordinary_suspend_checks_the_observed_mode_before_the_version
pub fn prepare_suspend_patch<E>(
    desired: &mut DynamicObject,
    actual: &DynamicObject,
    matches: impl FnOnce(&DynamicObject, &DynamicObject) -> Result<(), E>,
    version: impl for<'a> FnOnce(&'a DynamicObject) -> Result<&'a str, E>,
    rejected: impl FnOnce(&'static str) -> E,
) -> Result<Option<Value>, E> {
    let observed_mode = actual
        .data
        .pointer("/spec/operatingMode")
        .and_then(Value::as_str);
    let mode = match suspend_observed_mode(observed_mode) {
        SuspendObservedMode::Unsupported => {
            return Err(rejected("Sandbox operating mode is unsupported"));
        }
        mode => mode,
    };
    desired.data["spec"]["operatingMode"] = json!(observed_mode);
    matches(actual, desired)?;
    desired.data["spec"]["operatingMode"] = json!("Suspended");
    if matches!(mode, SuspendObservedMode::Suspended) {
        return Ok(None);
    }
    let version = version(actual)?;
    Ok(Some(
        json!({"metadata":{"uid":actual.uid(),"resourceVersion":version},
        "spec":{"operatingMode":"Suspended"}}),
    ))
}

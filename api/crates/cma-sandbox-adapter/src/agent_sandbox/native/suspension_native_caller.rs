use super::super::{api_error, model, parse_handle, rejected, AgentSandboxClient};
use super::RuntimeTransitionPermit;
use crate::{provider_model::ProviderSandboxRequest, HomeVolumeAttachment};
use cma_runtime_wire::runtime::RuntimeHandle;
use cma_sandbox_contract::{error::Result, runtime::RuntimeTransitionAction};
pub(in crate::agent_sandbox::native) use crate::suspend_handoff::SuspendHandoff;
use crate::{
    suspend_handoff::{PreparedKey, SuspendedKey},
    suspension_patch::{patch_suspended_member, SuspensionPatchError},
    suspension_policy::{
        permit_identity_matches, successor_matches, transition_version_route, TransitionVersion,
    },
};
use kube::{api::DynamicObject, ResourceExt};
use serde_json::json;

impl AgentSandboxClient {
    pub(super) fn remember_prepared_suspend(
        &self,
        runtime: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: Option<&HomeVolumeAttachment>,
        permit: &RuntimeTransitionPermit,
        desired: DynamicObject,
        actual: DynamicObject,
    ) {
        let Some(home) = home.filter(|home| home.request.policy.is_native_vct()) else {
            return;
        };
        let (Ok(request_sha256), Ok(home_identity)) =
            (crate::provider_request_digest(request), home.identity())
        else {
            return;
        };
        self.suspend_handoff.store_prepared(
            PreparedKey {
                runtime: runtime.clone(),
                request_sha256,
                home_identity,
                resource_version: permit.resource_version.clone(),
                operation_id: permit.operation_id.clone(),
            },
            desired,
            actual,
        );
    }

    pub(super) fn remember_suspended_native(
        &self,
        runtime: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: Option<&HomeVolumeAttachment>,
        desired: DynamicObject,
        updated: DynamicObject,
    ) {
        let Some(home) = home.filter(|home| home.request.policy.is_native_vct()) else {
            return;
        };
        let (Ok(request_sha256), Ok(home_identity)) =
            (crate::provider_request_digest(request), home.identity())
        else {
            return;
        };
        self.suspend_handoff.store_suspended(
            SuspendedKey {
                runtime: runtime.clone(),
                request_sha256,
                home_identity,
            },
            desired,
            updated,
        );
    }

    pub(super) fn take_suspended_native(
        &self,
        runtime: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: Option<&HomeVolumeAttachment>,
    ) -> Result<Option<(DynamicObject, DynamicObject)>> {
        let Some(home) = home.filter(|home| home.request.policy.is_native_vct()) else {
            return Ok(None);
        };
        let (name, _) = parse_handle(runtime)?;
        model::desired_at(&self.config, request, &self.control_token(name), name)?;
        self.native_runtime_home_origin(runtime, home)?;
        let key = SuspendedKey {
            runtime: runtime.clone(),
            request_sha256: crate::provider_request_digest(request)?,
            home_identity: home.identity()?,
        };
        Ok(self.suspend_handoff.take_suspended(&key))
    }

    /// Execute permitted native-home suspension directly from the freshly proved
    /// Phase 1 handoff, enforcing Kubernetes `(uid, resourceVersion)` CAS.
    /// Returns `Ok(true)` if suspended, or `Ok(false)` on cache miss or `409`
    /// conflict so the caller runs the full live `prove_native_home` path.
    pub(super) async fn try_suspend_from_prepared_handoff(
        &self,
        runtime: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: Option<&HomeVolumeAttachment>,
        permit: Option<&RuntimeTransitionPermit>,
    ) -> Result<bool> {
        let (Some(home), Some(permit)) = (
            home.filter(|home| home.request.policy.is_native_vct()),
            permit,
        ) else {
            return Ok(false);
        };
        let (name, _) = parse_handle(runtime)?;
        model::desired_at(&self.config, request, &self.control_token(name), name)?;
        self.native_runtime_home_origin(runtime, home)?;
        let key = PreparedKey {
            runtime: runtime.clone(),
            request_sha256: crate::provider_request_digest(request)?,
            home_identity: home.identity()?,
            resource_version: permit.resource_version.clone(),
            operation_id: permit.operation_id.clone(),
        };
        let Some((mut desired, actual)) = self.suspend_handoff.take_prepared(&key) else {
            return Ok(false);
        };
        desired.data["spec"]["operatingMode"] = json!("Suspended");
        let version = transition_version(&actual, Some(permit))?;
        let mut patch = json!({"metadata": {"uid": actual.uid(),
            "resourceVersion": version},
            "spec": {"operatingMode": "Suspended"}});
        self.capture_pause_node(&actual, request, &mut patch)
            .await?;
        let updated = match patch_suspended_member(&self.sandboxes, name, &actual, patch).await {
            Ok(updated) => updated,
            Err(error) if error.prepared_conflict() => return Ok(false),
            Err(error) => return Err(suspension_patch_error(error)),
        };
        self.matches(&updated, &desired)?;
        self.remember_suspended_native(runtime, request, Some(home), desired, updated);
        Ok(true)
    }

    pub(super) async fn native_home_desired(
        &self,
        runtime: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: &HomeVolumeAttachment,
    ) -> Result<(DynamicObject, DynamicObject)> {
        let (name, _) = parse_handle(runtime)?;
        // Keep the generic request guard before resource I/O, as desired_at does.
        model::desired_at(&self.config, request, &self.control_token(name), name)?;
        let origin = self.native_runtime_home_origin(runtime, home)?;
        let member = self.pools.prove_native_home(home).await?;
        let desired = self
            .pools
            .runtime_desired_for_member(origin, home, request, name, &member)?;
        Ok((desired, member))
    }

    pub(super) async fn resolve_desired_for_transition(
        &self,
        runtime: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: Option<&HomeVolumeAttachment>,
    ) -> Result<(DynamicObject, Option<DynamicObject>)> {
        if let Some(home) = home.filter(|home| home.request.policy.is_native_vct()) {
            let (desired, member) = self.native_home_desired(runtime, request, home).await?;
            return Ok((desired, Some(member)));
        }
        let (name, _) = parse_handle(runtime)?;
        self.desired_at_with_member(request, name).await
    }
}

// formal: blocked — Preserve the original Kubernetes and stale-owner errors. | Typed provider error | Map the original API error and keep the exact UID-change refusal. | suspension_http_tests::suspend_with_permit_patches_sandbox_without_pod_delete
pub(super) fn suspension_patch_error(error: SuspensionPatchError) -> crate::AdapterError {
    match error {
        SuspensionPatchError::Provider(error) => api_error(error),
        SuspensionPatchError::UidChanged => rejected("Sandbox UID changed during suspend"),
    }
}

// formal: blocked — Qualify the exact retained runtime transition permit. | RuntimeHandle decoding and Wire digest validation | Pass the original handle strings, controller UID, nonzero generation, resource version and checked operation digest. | suspension_http_tests::suspend_refuses_invalid_permit_identity_or_stale_version_before_write
pub(super) fn validate_permit_identity<'a>(
    runtime: &'a RuntimeHandle,
    permit: &RuntimeTransitionPermit,
) -> Result<(&'a str, &'a str)> {
    let (name, uid) = parse_handle(runtime)?;
    if !permit_identity_matches(
        &runtime.0,
        &permit.runtime.0,
        uid,
        &permit.controller_uid,
        permit.generation,
        &permit.resource_version,
        cma_runtime_wire::provider_finality::digest(&permit.operation_id),
    ) {
        return Err(rejected(
            "runtime transition permit has invalid provider identity",
        ));
    }
    Ok((name, uid))
}

pub(super) fn validate_permit(
    runtime: &RuntimeHandle,
    request: &ProviderSandboxRequest,
    permit: &RuntimeTransitionPermit,
    action: RuntimeTransitionAction,
) -> Result<()> {
    validate_permit_identity(runtime, permit)?;
    if permit.action != action || permit.generation != runtime_generation(request)? {
        return Err(rejected(
            "runtime transition permit differs from the admitted action",
        ));
    }
    Ok(())
}

// formal: blocked — Map the exact provider version result to the original transition errors. | Kubernetes metadata and Layer 3 AdapterError | Preserve missing or empty version before the stale permit refusal. | suspension_http_tests::suspend_refuses_invalid_permit_identity_or_stale_version_before_write
pub(super) fn transition_version<'a>(
    actual: &'a DynamicObject,
    permit: Option<&RuntimeTransitionPermit>,
) -> Result<&'a str> {
    match transition_version_route(
        actual.metadata.resource_version.as_deref(),
        permit.map(|permit| permit.resource_version.as_str()),
    ) {
        TransitionVersion::Current(version) => Ok(version),
        TransitionVersion::Missing => Err(rejected("missing resource version")),
        TransitionVersion::Changed => Err(rejected(
            "admitted runtime transition version is no longer current",
        )),
    }
}

pub(super) fn runtime_generation(request: &ProviderSandboxRequest) -> Result<u64> {
    request
        .metadata
        .get("cma/runtime-generation")
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|value| *value > 0)
        .ok_or_else(|| rejected("Sandbox runtime generation is absent"))
}

// formal: blocked — Render and qualify the admitted successor request. | Layer 3 request, provider URL renderer and map defaults | Preserve parsed generation, previous volume count and full request equality after the original scope rendering. | suspension_http_tests::scope_resume_refuses_unrelated_runtime_changes_before_kubernetes_io
pub(in crate::agent_sandbox::native) fn validate_successor(
    previous: &ProviderSandboxRequest,
    next: &ProviderSandboxRequest,
) -> Result<()> {
    let old = runtime_generation(previous)?;
    let new = runtime_generation(next)?;
    let mut expected = previous.clone();
    expected
        .metadata
        .insert("cma/runtime-generation".into(), new.to_string());
    expected
        .env
        .insert("CHRONO_RUNTIME_GENERATION".into(), new.to_string());
    if let Some(reaches) = next.env.get("CHRONO_SANDBOX_REACHES") {
        if !previous.env.contains_key("CHRONO_SANDBOX_REACHES") {
            return Err(rejected("Sandbox resume has no previous service scope"));
        }
        expected
            .env
            .insert("CHRONO_SANDBOX_REACHES".into(), reaches.clone());
        if let (Some(upstream), Some(platform)) = (
            previous.env.get("CHRONO_UPSTREAM_BASE_URL"),
            previous.env.get("CHRONO_PLATFORM_BASE_URL"),
        ) {
            // Reuse the renderer's scope selection; never accept an arbitrary
            // endpoint supplied in the next provider request.
            let reaches: Vec<_> = reaches.split(',').map(str::to_owned).collect();
            expected.env.insert(
                "CHRONO_UPSTREAM_BASE_URL".into(),
                crate::hosted_deployment::scoped_model_base_url(upstream, platform, &reaches),
            );
        }
    }
    // The fingerprint covers the new generation and scope. Image, home UID,
    // mounts, tool authority and every other request field must remain exact.
    expected.metadata.remove("cma/spec-sha256");
    let mut submitted = next.clone();
    submitted.metadata.remove("cma/spec-sha256");
    if !successor_matches(old, new, previous.volumes.len(), expected == submitted) {
        return Err(rejected(
            "Sandbox resume may change only generation and rendered service scope",
        ));
    }
    Ok(())
}

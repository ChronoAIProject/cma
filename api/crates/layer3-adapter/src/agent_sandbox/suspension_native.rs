use super::super::{
    api_error, model, parse_handle, rejected, resume_placement::ObservedPausePod,
    AgentSandboxClient,
};
use crate::{
    provider::ProviderSandboxRequest, HomeVolumeAttachment, Result, RuntimeHandle,
    RuntimeTransitionAction, RuntimeTransitionPermit,
};
use k8s_openapi::api::core::v1::Pod;
use kube::{
    api::{DeleteParams, DynamicObject, Patch, PatchParams, Preconditions},
    ResourceExt,
};
use serde_json::json;
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const HANDOFF_TTL: Duration = Duration::from_secs(5);
const MAX_HANDOFF_ENTRIES: usize = 256;

#[derive(Clone, PartialEq, Eq, Hash)]
struct PreparedKey {
    runtime: RuntimeHandle,
    request_sha256: String,
    home_identity: String,
    resource_version: String,
    operation_id: String,
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct SuspendedKey {
    runtime: RuntimeHandle,
    request_sha256: String,
    home_identity: String,
}

struct HandoffObjects {
    desired: DynamicObject,
    observed: DynamicObject,
    cached_at: Instant,
}

/// Short-lived, single-use handoff of freshly proved native-home Sandbox
/// authority across the sequential `prepare -> suspend -> verify_suspended`
/// phases of a single Pause. Every mutation still enforces Kubernetes
/// `(uid, resourceVersion)` CAS, and any cache miss, expiration, or 409
/// conflict falls back to a full live `prove_native_home` read.
#[derive(Default)]
pub(in crate::agent_sandbox) struct SuspendHandoff {
    prepared: Mutex<HashMap<PreparedKey, HandoffObjects>>,
    suspended: Mutex<HashMap<SuspendedKey, HandoffObjects>>,
}

impl SuspendHandoff {
    pub(in crate::agent_sandbox) fn invalidate(&self, runtime: &RuntimeHandle) {
        self.prepared
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .retain(|key, _| &key.runtime != runtime);
        self.suspended
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .retain(|key, _| &key.runtime != runtime);
    }

    fn store_prepared(&self, key: PreparedKey, desired: DynamicObject, actual: DynamicObject) {
        let now = Instant::now();
        let mut guard = self
            .prepared
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.len() >= MAX_HANDOFF_ENTRIES {
            guard.retain(|_, entry| now.duration_since(entry.cached_at) < HANDOFF_TTL);
        }
        guard.insert(
            key,
            HandoffObjects {
                desired,
                observed: actual,
                cached_at: now,
            },
        );
    }

    fn take_prepared(&self, key: &PreparedKey) -> Option<(DynamicObject, DynamicObject)> {
        let entry = self
            .prepared
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(key)?;
        (entry.cached_at.elapsed() < HANDOFF_TTL).then_some((entry.desired, entry.observed))
    }

    fn store_suspended(&self, key: SuspendedKey, desired: DynamicObject, updated: DynamicObject) {
        let now = Instant::now();
        let mut guard = self
            .suspended
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.len() >= MAX_HANDOFF_ENTRIES {
            guard.retain(|_, entry| now.duration_since(entry.cached_at) < HANDOFF_TTL);
        }
        guard.insert(
            key,
            HandoffObjects {
                desired,
                observed: updated,
                cached_at: now,
            },
        );
    }

    fn take_suspended(&self, key: &SuspendedKey) -> Option<(DynamicObject, DynamicObject)> {
        let entry = self
            .suspended
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(key)?;
        (entry.cached_at.elapsed() < HANDOFF_TTL).then_some((entry.desired, entry.observed))
    }
}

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
        let observed_pod = self
            .capture_pause_node(&actual, request, &mut patch)
            .await?;
        let updated = match self
            .sandboxes
            .patch(name, &PatchParams::default(), &Patch::Merge(patch))
            .await
        {
            Ok(updated) => updated,
            Err(kube::Error::Api(error)) if error.code == 409 => return Ok(false),
            Err(error) => return Err(api_error(error)),
        };
        if updated.uid() != actual.uid() {
            return Err(rejected("Sandbox UID changed during suspend"));
        }
        self.matches(&updated, &desired)?;
        self.remember_suspended_native(runtime, request, Some(home), desired, updated.clone());
        self.request_graceful_pod_delete(name, &updated, observed_pod)
            .await;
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

    /// Issue a UID-preconditioned graceful DELETE (preserving SIGTERM and clean RWOP unmount)
    /// right after patching `operatingMode: Suspended`, avoiding waiting for the controller watch.
    pub(super) async fn graceful_delete_owned_pod(&self, name: &str, sandbox_uid: &str, pod: &Pod) {
        if pod.metadata.deletion_timestamp.is_some()
            || !model::owned_pod(pod, &self.config, name, sandbox_uid)
        {
            return;
        }
        let Some(pod_uid) = pod.uid().filter(|uid| !uid.is_empty()) else {
            return;
        };
        let params = DeleteParams {
            preconditions: Some(Preconditions {
                uid: Some(pod_uid),
                resource_version: None,
            }),
            ..Default::default()
        };
        match self.pods.delete(name, &params).await {
            Ok(_) => {}
            Err(kube::Error::Api(error)) if matches!(error.code, 404 | 409 | 412) => {}
            Err(error) => {
                tracing::debug!(%error, pod = name, "early graceful Pod delete skipped during suspend");
            }
        }
    }

    pub(super) async fn request_graceful_pod_delete(
        &self,
        name: &str,
        sandbox: &DynamicObject,
        observed: ObservedPausePod,
    ) {
        let Some(sandbox_uid) = sandbox.uid().filter(|uid| !uid.is_empty()) else {
            return;
        };
        let pod = match observed {
            ObservedPausePod::Running(pod) => Some(pod),
            ObservedPausePod::NoDeleteNeeded => None,
            ObservedPausePod::Unchecked => self.pods.get_opt(name).await.ok().flatten(),
        };
        if let Some(pod) = pod {
            self.graceful_delete_owned_pod(name, &sandbox_uid, &pod)
                .await;
        }
    }
}

pub(super) fn validate_permit_identity<'a>(
    runtime: &'a RuntimeHandle,
    permit: &RuntimeTransitionPermit,
) -> Result<(&'a str, &'a str)> {
    let (name, uid) = parse_handle(runtime)?;
    if permit.runtime != *runtime
        || permit.controller_uid != uid
        || permit.generation == 0
        || permit.resource_version.is_empty()
        || !crate::provider_finality::digest(&permit.operation_id)
    {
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

pub(super) fn transition_version<'a>(
    actual: &'a DynamicObject,
    permit: Option<&RuntimeTransitionPermit>,
) -> Result<&'a str> {
    let version = actual
        .metadata
        .resource_version
        .as_deref()
        .filter(|version| !version.is_empty())
        .ok_or_else(|| rejected("missing resource version"))?;
    if permit.is_some_and(|permit| permit.resource_version != version) {
        return Err(rejected(
            "admitted runtime transition version is no longer current",
        ));
    }
    Ok(version)
}

pub(super) fn runtime_generation(request: &ProviderSandboxRequest) -> Result<u64> {
    request
        .metadata
        .get("cma/runtime-generation")
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|value| *value > 0)
        .ok_or_else(|| rejected("Sandbox runtime generation is absent"))
}

pub(in crate::agent_sandbox) fn validate_successor(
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
                crate::hosted::scoped_model_base_url(upstream, platform, &reaches),
            );
        }
    }
    // The fingerprint covers the new generation and scope. Image, home UID,
    // mounts, tool authority and every other request field must remain exact.
    expected.metadata.remove("cma/spec-sha256");
    let mut submitted = next.clone();
    submitted.metadata.remove("cma/spec-sha256");
    if new <= old || previous.volumes.is_empty() || expected != submitted {
        return Err(rejected(
            "Sandbox resume may change only generation and rendered service scope",
        ));
    }
    Ok(())
}

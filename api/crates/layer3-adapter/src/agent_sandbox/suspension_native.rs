use super::super::{
    model, parse_handle, rejected, resume_placement::ObservedPausePod, AgentSandboxClient,
};
use crate::{
    provider::ProviderSandboxRequest, HomeVolumeAttachment, Result, RuntimeHandle,
    RuntimeTransitionAction, RuntimeTransitionPermit,
};
use k8s_openapi::api::core::v1::Pod;
use kube::{
    api::{DeleteParams, DynamicObject, Preconditions},
    ResourceExt,
};

impl AgentSandboxClient {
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

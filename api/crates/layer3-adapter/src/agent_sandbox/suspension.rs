//! Retain one CRD and PVC while replacing only the stopped Pod incarnation.
use super::*;
use crate::provider::ProviderSandboxRequest;
use crate::{RuntimeTransitionAction, RuntimeTransitionPermit};
use kube::api::{Patch, PatchParams};
use serde_json::json;
use std::time::Duration;

const TRANSITION_FENCE_ANNOTATION: &str = "cma/runtime-transition-fence";

impl AgentSandboxClient {
    pub(crate) async fn prepare_transition(
        &self,
        runtime: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        operation_id: &str,
        action: RuntimeTransitionAction,
    ) -> Result<RuntimeTransitionPermit> {
        if !crate::provider_finality::digest(operation_id) {
            return Err(rejected("invalid runtime transition operation ID"));
        }
        let generation = runtime_generation(request)?;
        let (name, uid) = parse_handle(runtime)?;
        let (mut desired, prefetched) = self.desired_at_with_member(request, name).await?;
        let mode = match action {
            RuntimeTransitionAction::Suspend => "Running",
            RuntimeTransitionAction::Resume => "Suspended",
        };
        desired.data["spec"]["operatingMode"] = json!(mode);
        let actual = self
            .resolve_actual(runtime, prefetched, "Sandbox is absent")
            .await?;
        self.matches(&actual, &desired)?;
        if actual
            .annotations()
            .get(TRANSITION_FENCE_ANNOTATION)
            .map(String::as_str)
            == Some(operation_id)
        {
            return Err(rejected("runtime transition has already been fenced"));
        }
        Ok(RuntimeTransitionPermit {
            runtime: runtime.clone(),
            generation,
            controller_uid: uid.to_owned(),
            resource_version: transition_version(&actual, None)?.to_owned(),
            operation_id: operation_id.to_owned(),
            action,
        })
    }

    pub(crate) async fn fence_transition(
        &self,
        runtime: &RuntimeHandle,
        permit: &RuntimeTransitionPermit,
    ) -> Result<()> {
        let (name, _) = validate_permit_identity(runtime, permit)?;
        let actual = self
            .get(runtime)
            .await?
            .ok_or_else(|| unavailable("Sandbox is absent"))?;
        if transition_version(&actual, None)? != permit.resource_version {
            return Ok(());
        }
        let patch = json!({"metadata": {
            "uid": permit.controller_uid,
            "resourceVersion": permit.resource_version,
            "annotations": {TRANSITION_FENCE_ANNOTATION: permit.operation_id},
        }});
        let observed = match self
            .sandboxes
            .patch(name, &PatchParams::default(), &Patch::Merge(patch))
            .await
        {
            Ok(updated) => {
                self.owned(&updated)?;
                if updated.uid().as_deref() != Some(&permit.controller_uid)
                    || updated.annotations().get(TRANSITION_FENCE_ANNOTATION)
                        != Some(&permit.operation_id)
                {
                    return Err(rejected(
                        "runtime transition fence readback changed identity",
                    ));
                }
                updated
            }
            Err(kube::Error::Api(error)) if error.code == 409 => self
                .get(runtime)
                .await?
                .ok_or_else(|| unavailable("Sandbox is absent"))?,
            Err(error) => return Err(api_error(error)),
        };
        if transition_version(&observed, None)? == permit.resource_version {
            return Err(unavailable("runtime transition fence is unconfirmed"));
        }
        Ok(())
    }

    /// Idempotent suspension requires the exact admitted spec, UID and Pod absence.
    pub async fn suspend(
        &self,
        runtime: &RuntimeHandle,
        request: &ProviderSandboxRequest,
    ) -> Result<()> {
        self.suspend_inner(runtime, request, None).await
    }

    pub(crate) async fn suspend_with_permit(
        &self,
        runtime: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        permit: &RuntimeTransitionPermit,
    ) -> Result<()> {
        validate_permit(runtime, request, permit, RuntimeTransitionAction::Suspend)?;
        self.suspend_inner(runtime, request, Some(permit)).await
    }

    async fn suspend_inner(
        &self,
        runtime: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        permit: Option<&RuntimeTransitionPermit>,
    ) -> Result<()> {
        let (name, _) = parse_handle(runtime)?;
        let (mut desired, prefetched) = self.desired_at_with_member(request, name).await?;
        let actual = self
            .resolve_actual(runtime, prefetched, "Sandbox is absent")
            .await?;
        let mode = actual
            .data
            .pointer("/spec/operatingMode")
            .and_then(|v| v.as_str());
        if !matches!(mode, Some("Running" | "Suspended")) {
            return Err(rejected("Sandbox operating mode is unsupported"));
        }
        desired.data["spec"]["operatingMode"] = json!(mode);
        self.matches(&actual, &desired)?;
        desired.data["spec"]["operatingMode"] = json!("Suspended");
        if mode != Some("Suspended") {
            let version = transition_version(&actual, permit)?;
            let mut patch = json!({"metadata": {"uid": actual.uid(),
                "resourceVersion": version},
                "spec": {"operatingMode": "Suspended"}});
            self.capture_pause_node(&actual, request, &mut patch)
                .await?;
            let updated = self
                .sandboxes
                .patch(name, &PatchParams::default(), &Patch::Merge(patch))
                .await
                .map_err(api_error)?;
            if permit.is_some() {
                if updated.uid() != actual.uid() {
                    return Err(rejected("Sandbox UID changed during suspend"));
                }
                return self.matches(&updated, &desired);
            }
        } else if permit.is_some() {
            return Ok(());
        }
        self.wait_suspended(runtime, &desired).await
    }

    pub async fn resume(
        &self,
        runtime: &RuntimeHandle,
        previous: &ProviderSandboxRequest,
        next: &ProviderSandboxRequest,
    ) -> Result<()> {
        self.resume_inner(runtime, previous, next, None, None).await
    }

    pub(crate) async fn resume_with_home(
        &self,
        runtime: &RuntimeHandle,
        previous: &ProviderSandboxRequest,
        next: &ProviderSandboxRequest,
        home: &crate::HomeVolumeAttachment,
    ) -> Result<()> {
        self.resume_inner(
            runtime,
            previous,
            next,
            home.request.policy.is_native_vct().then_some(home),
            None,
        )
        .await
    }

    pub(crate) async fn resume_with_permit(
        &self,
        runtime: &RuntimeHandle,
        previous: &ProviderSandboxRequest,
        next: &ProviderSandboxRequest,
        home: Option<&crate::HomeVolumeAttachment>,
        permit: &RuntimeTransitionPermit,
    ) -> Result<()> {
        validate_permit(runtime, previous, permit, RuntimeTransitionAction::Resume)?;
        self.resume_inner(
            runtime,
            previous,
            next,
            home.filter(|home| home.request.policy.is_native_vct()),
            Some(permit),
        )
        .await
    }

    async fn resume_inner(
        &self,
        runtime: &RuntimeHandle,
        previous: &ProviderSandboxRequest,
        next: &ProviderSandboxRequest,
        home: Option<&crate::HomeVolumeAttachment>,
        permit: Option<&RuntimeTransitionPermit>,
    ) -> Result<()> {
        let mut timing = resume_timing::ResumeTiming::new();
        validate_successor(previous, next)?;
        let (name, _) = parse_handle(runtime)?;
        timing.completed("local_guard");
        let (mut before, mut desired, initial) = if let Some(home) = home {
            let (before, desired, member) = self
                .native_resume_desired(runtime, previous, next, home)
                .await?;
            (before, desired, Some(member))
        } else {
            (
                self.desired_at(previous, name).await?,
                self.desired_at(next, name).await?,
                None,
            )
        };
        before.data["spec"]["operatingMode"] = json!("Suspended");
        timing.completed("generation_proof_render");
        let actual = match initial {
            Some(actual) => actual,
            None => self
                .get(runtime)
                .await?
                .ok_or_else(|| unavailable("Suspended Sandbox is absent"))?,
        };
        if home.is_none() {
            self.verify_explicit_runtime_policy(&actual).await?;
        }
        // A lost acknowledgement may leave the admitted next generation Running.
        // This does not authorize another generation or another creation.
        if self.matches(&actual, &desired).is_ok() {
            resume_placement::verify_predecessor(&actual, previous)?;
            timing.completed("already_resumed");
            return Ok(());
        }
        self.matches(&actual, &before)?;
        if permit.is_some() {
            transition_version(&actual, permit)?;
        }
        let actual = self
            .wait_suspended_object(runtime, &before, Some(actual))
            .await?;
        timing.completed("wait_suspended");
        let version = transition_version(&actual, permit)?;
        if let Some(home) = home {
            let origin = self.native_runtime_home_origin(runtime, home)?;
            self.admit_resume_placement(&actual, origin, next, &mut desired)
                .await?;
        }
        let patch = resume_placement::generation_patch(&actual, &mut desired, version)?;
        let updated = self
            .sandboxes
            .patch(name, &PatchParams::default(), &Patch::Merge(patch))
            .await
            .map_err(api_error)?;
        if updated.uid() != actual.uid() {
            return Err(rejected("Sandbox UID changed during resume"));
        }
        self.matches(&updated, &desired)?;
        timing.completed("generation_patch");
        Ok(())
    }

    async fn native_resume_desired(
        &self,
        runtime: &RuntimeHandle,
        previous: &ProviderSandboxRequest,
        next: &ProviderSandboxRequest,
        home: &crate::HomeVolumeAttachment,
    ) -> Result<(DynamicObject, DynamicObject, DynamicObject)> {
        let (name, _) = parse_handle(runtime)?;
        // Keep the generic request guard before resource I/O, as desired_at does.
        model::desired_at(&self.config, previous, &self.control_token(name), name)?;
        let origin = self.native_runtime_home_origin(runtime, home)?;
        // Both generations retain this persisted attachment. Acquire its complete
        // Claim/Sandbox/PVC authority once, then render without additional reads.
        // The CAS patch enforces resourceVersion + UID atomicity on commit.
        let graph = self.pools.prove_native_home(home);
        let policy = self.verify_native_runtime_policy(runtime, home);
        tokio::pin!(graph, policy);
        // Consume graph errors first. A proven retained upgrade must not wait
        // for retired definitions, even when their speculative reads stall.
        let (member, policy_result) = tokio::select! {
            member = &mut graph => (member?, None),
            result = &mut policy => (graph.await?, Some(result)),
        };
        if !self.pools.retained_upgrade_policy(&member, origin)? {
            match policy_result {
                Some(result) => result?,
                None => policy.await?,
            }
        }
        let before = self
            .pools
            .runtime_desired_for_member(origin, home, previous, name, &member)?;
        model::desired_at(&self.config, next, &self.control_token(name), name)?;
        let desired = self
            .pools
            .runtime_desired_for_member(origin, home, next, name, &member)?;
        Ok((before, desired, member))
    }

    /// Observation is also used after restart, without requiring a live runtime HTTP endpoint.
    pub async fn verify_suspended(
        &self,
        runtime: &RuntimeHandle,
        request: &ProviderSandboxRequest,
    ) -> Result<()> {
        let (name, uid) = parse_handle(runtime)?;
        let (mut desired, prefetched) = self.desired_at_with_member(request, name).await?;
        desired.data["spec"]["operatingMode"] = json!("Suspended");
        let initial = self.suspended_initial(uid, prefetched);
        self.wait_suspended_object(runtime, &desired, initial)
            .await
            .map(|_| ())
    }

    pub(super) async fn wait_suspended(
        &self,
        runtime: &RuntimeHandle,
        desired: &DynamicObject,
    ) -> Result<()> {
        self.wait_suspended_object(runtime, desired, None)
            .await
            .map(|_| ())
    }

    async fn wait_suspended_object(
        &self,
        runtime: &RuntimeHandle,
        desired: &DynamicObject,
        mut initial: Option<DynamicObject>,
    ) -> Result<DynamicObject> {
        let (name, uid) = parse_handle(runtime)?;
        tokio::time::timeout(Duration::from_secs(120), async {
            let started = tokio::time::Instant::now();
            loop {
                let actual = match initial.take() {
                    Some(actual) => actual,
                    None => self
                        .get(runtime)
                        .await?
                        .ok_or_else(|| unavailable("Suspended Sandbox is absent"))?,
                };
                self.matches(&actual, desired)?;
                let pods = self
                    .pods
                    .list(
                        &ListParams::default()
                            .labels(&pods::selector(name))
                            .limit(100),
                    )
                    .await
                    .map_err(api_error)?;
                if pods
                    .metadata
                    .continue_
                    .is_some_and(|cursor| !cursor.is_empty())
                {
                    return Err(unavailable(
                        "Sandbox suspension Pod inventory is incomplete",
                    ));
                }
                if !pods.items.iter().any(|pod| {
                    pod.metadata
                        .owner_references
                        .as_ref()
                        .is_some_and(|owners| owners.iter().any(|owner| owner.uid == uid))
                }) {
                    return Ok(actual);
                }
                tokio::time::sleep(super::observation::refresh_delay(started.elapsed())).await;
            }
        })
        .await
        .map_err(|_| unavailable("Sandbox suspension is waiting for Pod removal"))?
    }
}

fn validate_permit_identity<'a>(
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

fn validate_permit(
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

fn transition_version<'a>(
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

fn runtime_generation(request: &ProviderSandboxRequest) -> Result<u64> {
    request
        .metadata
        .get("cma/runtime-generation")
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|value| *value > 0)
        .ok_or_else(|| rejected("Sandbox runtime generation is absent"))
}

pub(super) fn validate_successor(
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

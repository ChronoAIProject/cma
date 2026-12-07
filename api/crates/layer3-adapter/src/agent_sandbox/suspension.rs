//! Retain one CRD and PVC while replacing only the stopped Pod incarnation.
use super::*;
use crate::provider::ProviderSandboxRequest;
use crate::{HomeVolumeAttachment, RuntimeTransitionAction, RuntimeTransitionPermit};
use kube::api::{Patch, PatchParams};
use serde_json::json;
use std::time::Duration;

#[path = "suspension_native.rs"]
mod native;
use native::{runtime_generation, transition_version, validate_permit, validate_permit_identity};
pub(super) use native::{validate_successor, SuspendHandoff};

const TRANSITION_FENCE_ANNOTATION: &str = "cma/runtime-transition-fence";

impl AgentSandboxClient {
    pub(crate) async fn prepare_transition(
        &self,
        runtime: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        operation_id: &str,
        action: RuntimeTransitionAction,
    ) -> Result<RuntimeTransitionPermit> {
        self.prepare_transition_with_home(runtime, request, None, operation_id, action)
            .await
    }

    pub(crate) async fn prepare_transition_with_home(
        &self,
        runtime: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: Option<&HomeVolumeAttachment>,
        operation_id: &str,
        action: RuntimeTransitionAction,
    ) -> Result<RuntimeTransitionPermit> {
        if !crate::provider_finality::digest(operation_id) {
            return Err(rejected("invalid runtime transition operation ID"));
        }
        let generation = runtime_generation(request)?;
        let (_, uid) = parse_handle(runtime)?;
        let (mut desired, prefetched) = self
            .resolve_desired_for_transition(runtime, request, home)
            .await?;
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
        let permit = RuntimeTransitionPermit {
            runtime: runtime.clone(),
            generation,
            controller_uid: uid.to_owned(),
            resource_version: transition_version(&actual, None)?.to_owned(),
            operation_id: operation_id.to_owned(),
            action,
        };
        if action == RuntimeTransitionAction::Suspend {
            self.remember_prepared_suspend(runtime, request, home, &permit, desired, actual);
        }
        Ok(permit)
    }

    pub(crate) async fn fence_transition(
        &self,
        runtime: &RuntimeHandle,
        permit: &RuntimeTransitionPermit,
    ) -> Result<()> {
        let (name, _) = validate_permit_identity(runtime, permit)?;
        self.suspend_handoff.invalidate(runtime);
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
        self.suspend_inner(runtime, request, None, None).await
    }

    pub(crate) async fn suspend_with_home(
        &self,
        runtime: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: Option<&HomeVolumeAttachment>,
    ) -> Result<()> {
        self.suspend_inner(runtime, request, home, None).await
    }

    pub(crate) async fn suspend_with_permit(
        &self,
        runtime: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        permit: &RuntimeTransitionPermit,
    ) -> Result<()> {
        self.suspend_with_permit_and_home(runtime, request, None, permit)
            .await
    }

    pub(crate) async fn suspend_with_permit_and_home(
        &self,
        runtime: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: Option<&HomeVolumeAttachment>,
        permit: &RuntimeTransitionPermit,
    ) -> Result<()> {
        validate_permit(runtime, request, permit, RuntimeTransitionAction::Suspend)?;
        self.suspend_inner(runtime, request, home, Some(permit))
            .await
    }

    async fn suspend_inner(
        &self,
        runtime: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: Option<&HomeVolumeAttachment>,
        permit: Option<&RuntimeTransitionPermit>,
    ) -> Result<()> {
        if self
            .try_suspend_from_prepared_handoff(runtime, request, home, permit)
            .await?
        {
            return Ok(());
        }
        let (name, uid) = parse_handle(runtime)?;
        let (mut desired, prefetched) = self
            .resolve_desired_for_transition(runtime, request, home)
            .await?;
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
            let observed_pod = self
                .capture_pause_node(&actual, request, &mut patch)
                .await?;
            let updated = self
                .sandboxes
                .patch(name, &PatchParams::default(), &Patch::Merge(patch))
                .await
                .map_err(api_error)?;
            if updated.uid() != actual.uid() {
                return Err(rejected("Sandbox UID changed during suspend"));
            }
            self.matches(&updated, &desired)?;
            if permit.is_some() {
                self.remember_suspended_native(runtime, request, home, desired, updated.clone());
                self.request_graceful_pod_delete(name, &updated, observed_pod)
                    .await;
                return Ok(());
            }
            match observed_pod {
                resume_placement::ObservedPausePod::Running(pod) => {
                    self.graceful_delete_owned_pod(name, uid, &pod).await;
                    return self
                        .wait_suspended_object(runtime, &desired, Some(updated))
                        .await
                        .map(|_| ());
                }
                resume_placement::ObservedPausePod::NoDeleteNeeded => {
                    return self
                        .wait_suspended_object(runtime, &desired, Some(updated))
                        .await
                        .map(|_| ());
                }
                resume_placement::ObservedPausePod::Unchecked => {
                    let started = tokio::time::Instant::now();
                    let pod = self.pods.get_opt(name).await.map_err(api_error)?;
                    let owned_pod = pod.filter(|pod| {
                        pod.metadata
                            .owner_references
                            .as_ref()
                            .is_some_and(|owners| owners.iter().any(|owner| owner.uid == uid))
                    });
                    let Some(pod) = owned_pod else {
                        return Ok(());
                    };
                    if pod.metadata.deletion_timestamp.is_none() {
                        self.graceful_delete_owned_pod(name, uid, &pod).await;
                    }
                    tokio::time::sleep(super::observation::refresh_delay(started.elapsed())).await;
                    return self.wait_suspended(runtime, &desired).await;
                }
            }
        } else if permit.is_some() {
            return Ok(());
        }
        self.wait_suspended_object(runtime, &desired, Some(actual))
            .await
            .map(|_| ())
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
        self.verify_suspended_with_home(runtime, request, None)
            .await
    }

    pub(crate) async fn verify_suspended_with_home(
        &self,
        runtime: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: Option<&HomeVolumeAttachment>,
    ) -> Result<()> {
        if let Some((desired, updated)) = self.take_suspended_native(runtime, request, home)? {
            return self
                .wait_suspended_object(runtime, &desired, Some(updated))
                .await
                .map(|_| ());
        }
        let (_, uid) = parse_handle(runtime)?;
        let (mut desired, prefetched) = self
            .resolve_desired_for_transition(runtime, request, home)
            .await?;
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
                let (actual, pod) = match initial.take() {
                    Some(actual) => {
                        self.matches(&actual, desired)?;
                        (actual, self.pods.get_opt(name).await.map_err(api_error)?)
                    }
                    None => {
                        let (actual, pod) =
                            tokio::join!(self.get(runtime), self.pods.get_opt(name));
                        let actual =
                            actual?.ok_or_else(|| unavailable("Suspended Sandbox is absent"))?;
                        self.matches(&actual, desired)?;
                        (actual, pod.map_err(api_error)?)
                    }
                };
                let still_owned = pod.as_ref().is_some_and(|pod| {
                    pod.metadata
                        .owner_references
                        .as_ref()
                        .is_some_and(|owners| owners.iter().any(|owner| owner.uid == uid))
                });
                if !still_owned {
                    return Ok(actual);
                }
                tokio::time::sleep(super::observation::refresh_delay(started.elapsed())).await;
            }
        })
        .await
        .map_err(|_| unavailable("Sandbox suspension is waiting for Pod removal"))?
    }
}

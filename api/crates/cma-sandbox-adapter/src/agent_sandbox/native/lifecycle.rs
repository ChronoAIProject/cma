use super::{
    api_error, discovery, handle, model, parse_handle, rejected, unavailable, AgentSandboxClient,
    SPEC_ANNOTATION,
};
use crate::provider_model::ProviderSandboxRequest;
use cma_runtime_wire::runtime::RuntimeHandle;
use cma_sandbox_contract::{
    error::Result,
    provider_finality::{RuntimeFinalityReceipt, RuntimeProviderIncarnation, RuntimeProvisionReceipt},
};
use crate::{
    lifecycle::{self},
    lifecycle_policy::{
        legacy_volume_scope_matches, lifecycle_create_authority, lifecycle_incarnation_matches,
        lifecycle_member_exists, CreateAuthority, LifecycleIncarnation,
    },
};
use k8s_openapi::api::core::v1::Pod;
use kube::{api::DynamicObject, ResourceExt};
#[cfg(test)]
use serde_json::json;
use std::time::Duration;

impl AgentSandboxClient {
    /// Verify API server reachability and agent-sandbox CRD registration via
    /// API discovery without issuing any Kubernetes resource LIST calls.
    // formal: blocked — Pass original version and API discovery routes in the original order. | Typed client and discovery retry port | Preserve the existing typed caller contract. | agent_sandbox::native::http_tests::preflight_uses_only_original_discovery_routes
    pub async fn preflight(&self) -> Result<()> {
        lifecycle::preflight(
            async {
                discovery::read("version", || self.client.apiserver_version())
                    .await
                    .map(|_| ())
            },
            discovery::read("sandboxes", || {
                self.client
                    .list_api_group_resources("agents.x-k8s.io/v1beta1")
            }),
            discovery::read("warm_pools", || {
                self.client
                    .list_api_group_resources("extensions.agents.x-k8s.io/v1beta1")
            }),
        )
        .await
    }

    // formal: blocked — Resolve the original typed request name before rendering. | Layer 3 provider request | Preserve the existing typed caller contract. | agent_sandbox::native::http_tests::foreign_home_claim_is_refused_before_creating_sandbox
    async fn desired(&self, request: &ProviderSandboxRequest) -> Result<DynamicObject> {
        self.desired_at(request, &model::name(request)?).await
    }

    // formal: blocked — Carry the existing desired provider object alone. | Original member rendering | Preserve the existing typed caller contract. | agent_sandbox::native::http_tests::pvc_mount_requires_the_exact_admitted_uid_even_with_identical_labels
    pub(super) async fn desired_at(
        &self,
        request: &ProviderSandboxRequest,
        name: &str,
    ) -> Result<DynamicObject> {
        self.desired_at_with_member(request, name)
            .await
            .map(|(desired, _)| desired)
    }

    // formal: blocked — Render the existing provider object before asking Adapter to qualify the exact PVCs. | Native Home origin and Layer 3 provider type | Preserve the existing typed caller contract. | agent_sandbox::native::http_tests::pvc_mount_requires_the_exact_admitted_uid_even_with_identical_labels
    pub(super) async fn desired_at_with_member(
        &self,
        request: &ProviderSandboxRequest,
        name: &str,
    ) -> Result<(DynamicObject, Option<DynamicObject>)> {
        let desired = model::desired_at(&self.config, request, &self.control_token(name), name)?;
        lifecycle::resolve_desired(
            &self.claims,
            desired,
            &request.volumes,
            |claim| async move {
                let origin = self.pools.volume_origin(&claim).await?;
                Ok((claim, origin))
            },
            |origin| async move {
                self.pools
                    .runtime_desired_with_member(&origin, request, name)
                    .await
            },
            |claim| self.verify_legacy_desired_volume(claim, request),
        )
        .await
    }

    // formal: blocked — Decode and qualify the original legacy Home allocation and bind the exact provider UID. | Layer 3 Home request, Kubernetes PVC and Serde | Preserve malformed allocation, allocation validation, scope, UID and Home identity precedence. | agent_sandbox::native::http_tests::pvc_mount_requires_the_exact_admitted_uid_even_with_identical_labels
    fn verify_legacy_desired_volume(
        &self,
        claim: &k8s_openapi::api::core::v1::PersistentVolumeClaim,
        request: &ProviderSandboxRequest,
    ) -> Result<()> {
        let allocation: crate::HomeVolumeRequest = claim
            .annotations()
            .get("cma/home-allocation")
            .and_then(|value| serde_json::from_str(value).ok())
            .ok_or_else(|| rejected("PVC has no CMA allocation authority"))?;
        allocation.validate()?;
        if !legacy_volume_scope_matches(
            claim.namespace().as_deref(),
            &self.config.namespace,
            claim
                .labels()
                .get("cma/home-managed-by")
                .map(String::as_str),
            &self.config.deployment,
            claim.metadata.deletion_timestamp.is_some(),
            request.metadata.get("cma/sandbox").map(String::as_str),
            &allocation.sandbox_id,
        ) || !lifecycle_member_exists(
            claim
                .annotations()
                .get("cma/home-request-sha256")
                .map(String::as_str),
            &allocation.computed_sha256(),
        ) {
            return Err(rejected("PVC belongs to another runtime or deployment"));
        }
        let attachment = crate::HomeVolumeAttachment {
            receipt: crate::HomeVolumeReceipt {
                native_authority: None,
                volume_id: allocation.volume_id.clone(),
                request_sha256: allocation.computed_sha256(),
                storage_reference: claim.name_any(),
                storage_generation: claim.uid().ok_or_else(|| rejected("PVC has no UID"))?,
            },
            request: allocation,
        };
        if !lifecycle_member_exists(
            request
                .metadata
                .get("cma/home-identity")
                .map(String::as_str),
            &attachment.identity()?,
        ) {
            return Err(rejected("PVC UID differs from its admitted home binding"));
        }
        Ok(())
    }

    // formal: blocked — Verify original ownership and the typed native origin before the Adapter metadata and spec check. | Original Layer 3 native origin and spec renderer | Preserve the existing typed caller contract. | agent_sandbox::native::http_tests::lost_create_response_recovers_same_uid_and_changed_spec_is_refused
    pub(super) fn matches(&self, actual: &DynamicObject, desired: &DynamicObject) -> Result<()> {
        self.owned(actual)?;
        if let Some(encoded) = desired.annotations().get(super::NATIVE_HOME_ANNOTATION) {
            let origin: super::NativePoolHomeOrigin = serde_json::from_str(encoded)
                .map_err(|_| rejected("invalid native runtime origin"))?;
            self.pools.member_owned(actual, &origin.claim)?;
            if !lifecycle_member_exists(actual.uid().as_deref(), &origin.sandbox_uid) {
                return Err(rejected("native Sandbox UID differs from its adopted home"));
            }
        }
        let legacy = self.pools.legacy_init_containers_desired(actual, desired)?;
        let desired = legacy.as_ref().unwrap_or(desired);
        lifecycle::validate_admitted(
            actual,
            desired,
            super::pool::runtime_upgrade::UPGRADE_ANNOTATION,
            SPEC_ANNOTATION,
            || model::spec_annotation_matches(actual, desired),
            |admitted| super::resume_placement::verify_affinity(actual, desired, admitted),
            super::pool::contains_spec,
            || cma_sandbox_contract::error::AdapterError::AdmittedSandboxSpecDrift,
        )
    }

    // formal: blocked — Choose the original journaled or ordinary Create flow and keep the exact request and retained origin. | Layer 3 Create journal and Kubernetes dispatch | Preserve the existing typed caller contract. | agent_sandbox::native::http_tests::lost_create_response_recovers_same_uid_and_changed_spec_is_refused
    pub async fn create(&self, request: &ProviderSandboxRequest) -> Result<RuntimeHandle> {
        let desired = self.desired(request).await?;
        let authority = lifecycle_create_authority(
            crate::create_allocation::ALLOCATION_DISPATCH
                .try_with(|_| ())
                .is_ok(),
            request
                .metadata
                .get(ProviderSandboxRequest::NATIVE_ALLOCATION_KEY)
                .map(String::as_str),
        );
        if matches!(authority, CreateAuthority::Missing) {
            return Err(rejected(
                "journaled Create lacks an admitted allocation key",
            ));
        }
        if let CreateAuthority::Journaled(key) = authority {
            let identity = crate::hosted_deployment::provider_request_identity(request)?;
            model::allocation_sandbox_id(key, &identity.sandbox_id)?;
            let post = super::allocation_dispatch::recorded_post(
                &identity.sandbox_id,
                identity.generation,
                &self.scope,
                crate::create_allocation::AllocationResource::Sandbox,
                &desired,
            )?
            .ok_or_else(|| rejected("journaled Create lacks dispatch authority"))?;
            let object = super::allocation_dispatch::create(
                &self.sandboxes,
                &desired,
                post,
                |actual, desired| self.matches(actual, desired),
            )
            .await?;
            return handle(&object);
        }
        if let CreateAuthority::Ordinary(Some(key)) = authority {
            let identity = crate::hosted_deployment::provider_request_identity(request)?;
            model::allocation_sandbox_id(key, &identity.sandbox_id)?;
        }
        let object = lifecycle::create_or_observe(&self.sandboxes, &desired).await?;
        self.matches(&object, &desired)?;
        handle(&object)
    }

    // formal: blocked — Read the original parsed handle before binding its existing desired object. | Layer 3 typed provider request | Preserve the existing typed caller contract. | agent_sandbox::native::http_tests::lost_create_response_recovers_same_uid_and_changed_spec_is_refused
    pub async fn validate_request(
        &self,
        runtime: &RuntimeHandle,
        request: &ProviderSandboxRequest,
    ) -> Result<Option<DynamicObject>> {
        let (name, _) = parse_handle(runtime)?;
        let Some(actual) = self.get(runtime).await? else {
            return Ok(None);
        };
        let desired = self.desired_at(request, name).await?;
        self.matches(&actual, &desired)?;
        Ok(Some(actual))
    }

    // formal: blocked — Project the original qualified readiness binding. | Native readiness outcome | Preserve the existing typed caller contract. | agent_sandbox::native::http_tests::observation_tests::readiness_retry_requires_fresh_generation_proof_and_preserves_original_pod_binding
    pub async fn wait_ready(
        &self,
        runtime: &RuntimeHandle,
        timeout: Duration,
    ) -> Result<super::PodBinding> {
        self.wait_ready_objects(runtime, timeout)
            .await
            .map(|(_, _, binding)| binding)
    }

    // formal: blocked — Keep the three original readiness outcomes. | Kubernetes and typed startup errors | Preserve the existing typed caller contract. | agent_sandbox::native::http_tests::observation_tests::wait_ready_fails_fast_on_terminal_container_waiting_reasons
    pub(super) async fn wait_ready_objects(
        &self,
        runtime: &RuntimeHandle,
        timeout: Duration,
    ) -> Result<(DynamicObject, Pod, super::PodBinding)> {
        match self
            .wait_ready_for_target_generation(runtime, timeout, None, None)
            .await?
        {
            super::WaitReadyOutcome::Ready(ready) => Ok(ready),
            super::WaitReadyOutcome::TargetStartupExited(exit) => {
                Err(cma_sandbox_contract::error::AdapterError::RuntimeTargetStartupExited(exit))
            }
            super::WaitReadyOutcome::WaitingBlocked { reason, .. } => Err(unavailable(&format!(
                "Sandbox runtime container is stuck in {reason}"
            ))),
        }
    }

    /// The caller coordinates its Agent writers before changing operating mode.
    // formal: blocked — Delegate the original owned member mode change. | Layer 3 ownership and Kubernetes patch | Preserve the existing typed caller contract. | agent_sandbox::native::http_tests::suspend_and_delete_send_exact_uid_version_and_foreground_policy
    pub async fn set_suspended(&self, runtime: &RuntimeHandle, suspended: bool) -> Result<()> {
        lifecycle::set_suspended(&self.sandboxes, self.get(runtime), suspended, |updated| {
            self.owned(updated)
        })
        .await
    }

    // formal: blocked — Read the original runtime before starting provider deletion. | Layer 3 typed handle and original member API | Preserve the existing typed caller contract. | agent_sandbox::native::http_tests::suspend_and_delete_send_exact_uid_version_and_foreground_policy
    pub async fn delete(&self, runtime: &RuntimeHandle) -> Result<()> {
        let object = self.get(runtime).await?;
        self.delete_observed(runtime, object).await
    }

    // formal: blocked — Supply exact original Claim and member operations to the Adapter deletion driver. | Layer 3 native origin and Kubernetes API | Preserve the existing typed caller contract. | agent_sandbox::native::http_tests::deletion_observes_original_crd_uid_even_when_its_management_label_changes
    pub(super) async fn delete_observed(
        &self,
        runtime: &RuntimeHandle,
        object: Option<DynamicObject>,
    ) -> Result<()> {
        lifecycle::delete_observed(
            &self.sandboxes,
            object,
            |actual| async move {
                let origin = self
                    .retirement_pool_origin(runtime, actual.as_ref())
                    .await?;
                Ok((actual, origin))
            },
            |origin: super::NativePoolHomeOrigin| async move {
                self.pools.delete_claim(&origin.claim).await?;
                Ok(origin)
            },
            async { self.wait_absent(runtime).await.map(|_| ()) },
            |origin: super::NativePoolHomeOrigin| async move {
                self.pools.wait_claim_absent(&origin.claim).await
            },
        )
        .await
    }

    // formal: blocked — Use only the original provider Create result to build the unchanged receipt. | Layer 3 receipt and original Wire digest | Preserve the existing typed caller contract. | agent_sandbox::native::http_tests::receipted_native_create_and_delete_keep_the_original_incarnation
    pub async fn create_receipted(
        &self,
        request: &ProviderSandboxRequest,
        operation_id: &str,
        request_sha256: &str,
    ) -> Result<RuntimeProvisionReceipt> {
        let desired = self.desired(request).await?;
        let before_version = "absent-get".to_owned();
        let object = lifecycle::create_receipted(&self.sandboxes, &desired).await?;
        self.matches(&object, &desired)?;
        let receipt = RuntimeProvisionReceipt::new(
            operation_id.into(),
            request_sha256.into(),
            cma_runtime_wire::provider_finality::provider_request_digest(&object)?,
            handle(&object)?,
            self.incarnation(&object)?,
            before_version,
        );
        receipt.validate()?;
        Ok(receipt)
    }

    // formal: blocked — Construct the original provider incarnation after ownership. | Kubernetes metadata and Wire digest | Preserve the existing typed caller contract. | agent_sandbox::native::http_tests::receipted_native_create_and_delete_keep_the_original_incarnation
    fn incarnation(&self, object: &DynamicObject) -> Result<RuntimeProviderIncarnation> {
        self.owned(object)?;
        Ok(RuntimeProviderIncarnation::new(
            self.scope.clone(),
            self.config.namespace.clone(),
            object.name_any(),
            object.uid().ok_or_else(|| rejected("missing UID"))?,
            object.metadata.generation.unwrap_or(1),
            object
                .resource_version()
                .ok_or_else(|| rejected("missing resource version"))?,
            cma_runtime_wire::provider_finality::provider_request_digest(&(
                object.annotations(),
                &object.data["spec"],
            ))?,
        ))
    }

    // formal: blocked — Validate the original typed receipt and incarnation before the original delete and finality verification. | Layer 3 typed receipt and Kubernetes finality | Preserve the existing typed caller contract. | agent_sandbox::native::http_tests::receipted_native_create_and_delete_keep_the_original_incarnation
    pub async fn finalize(
        &self,
        original: &RuntimeProvisionReceipt,
        operation_id: &str,
    ) -> Result<RuntimeFinalityReceipt> {
        original.validate()?;
        let object = self
            .get(original.handle())
            .await?
            .ok_or_else(|| unavailable("original Sandbox is absent before receipted deletion"))?;
        let incarnation = self.incarnation(&object)?;
        if !lifecycle_incarnation_matches(
            incarnation_fields(&incarnation),
            incarnation_fields(original.incarnation()),
        ) {
            return Err(rejected("Sandbox incarnation changed before deletion"));
        }
        let digest = lifecycle::delete_receipted(&self.sandboxes, &object).await?;
        let (sandbox_version, pod_version) = self.wait_absent(original.handle()).await?;
        let receipt = RuntimeFinalityReceipt::new(
            original.clone(),
            operation_id.into(),
            object
                .resource_version()
                .ok_or_else(|| rejected("missing resource version"))?,
            digest,
            sandbox_version,
            pod_version,
        );
        receipt.validate()?;
        Ok(receipt)
    }

    // formal: blocked — Wait under the same original typed UID and Pod absence source. | Layer 3 handle and Adapter provider waits | Preserve the existing typed caller contract. | agent_sandbox::native::http_tests::deletion_retry_waits_for_the_original_pod_even_after_the_crd_is_gone
    pub(super) async fn wait_absent(&self, runtime: &RuntimeHandle) -> Result<(String, String)> {
        let (name, uid) = parse_handle(runtime)?;
        lifecycle::wait_absent(&self.sandboxes, name, uid, || {
            self.pools.member_pod_absence_version(name, uid)
        })
        .await
    }
}

// formal: no decision — Borrow each original provider incarnation field used to authorize deletion.
fn incarnation_fields(incarnation: &RuntimeProviderIncarnation) -> LifecycleIncarnation<'_> {
    LifecycleIncarnation {
        scope: incarnation.scope().as_str(),
        namespace: incarnation.namespace(),
        name: incarnation.name(),
        uid: incarnation.uid(),
        generation: incarnation.generation(),
        identity_digest: incarnation.identity_sha256(),
    }
}

pub(super) use lifecycle::delete_parameters;

#[cfg(test)]
#[path = "lifecycle_tests.rs"]
mod tests;

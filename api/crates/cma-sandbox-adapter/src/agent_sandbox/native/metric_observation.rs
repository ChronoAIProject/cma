//! Retain the public identity read and the original typed Home checks.
use super::{api_error, model, rejected, unavailable, AgentSandboxClient};
use crate::HomeVolumeAttachment;
use cma_runtime_wire::runtime::RuntimeHandle;
use cma_sandbox_contract::error::Result;
use crate::metric_observation::{self, MetricIdentity};
use kube::api::DynamicObject;

impl AgentSandboxClient {
    // formal: core — Supply the existing Home, retained authority and exact member read to the bounded metric operation. | cma_sandbox_adapter::metric_observation::metric_identity
    pub async fn metric_identity(
        &self,
        home: &HomeVolumeAttachment,
        runtime: Option<(&RuntimeHandle, u64)>,
    ) -> Result<MetricIdentity> {
        metric_observation::metric_identity(
            async {
                home.validate_for(&home.request.sandbox_id)?;
                let origin = home
                    .receipt
                    .native_authority
                    .as_deref()
                    .ok_or_else(|| rejected("unsupported metric identity cohort"))?;
                origin.validate_for(
                    &self.config.namespace,
                    &self.config.deployment,
                    &home.request,
                )?;
                let member = self.pools.prove_native_home(home).await?;
                let identity = MetricIdentity {
                    namespace: self.config.namespace.clone(),
                    deployment: self.config.deployment.clone(),
                    native_sandbox_uid: origin.sandbox_uid.clone(),
                    claim_uid: origin.claim.uid.clone(),
                    pvc_name: home.receipt.storage_reference.clone(),
                    pvc_uid: origin.pvc_uid.clone(),
                    runtime: None,
                };
                Ok((identity, member))
            },
            runtime,
            |member, handle, generation| async move {
                self.metric_runtime(&member, home, handle, generation).await
            },
            unavailable,
        )
        .await
    }
    // formal: core — Use the same persisted Home, optional generation, Pod owner and typed provider projection. | cma_sandbox_adapter::metric_observation::metric_runtime
    async fn metric_runtime(
        &self,
        member: &DynamicObject,
        home: &HomeVolumeAttachment,
        handle: &RuntimeHandle,
        generation: u64,
    ) -> Result<metric_observation::MetricRuntime> {
        let origin = home
            .receipt
            .native_authority
            .as_deref()
            .ok_or_else(|| rejected("native home authority missing"))?;
        metric_observation::metric_runtime(
            &self.pods,
            member,
            &home.request.sandbox_id,
            generation,
            &home.receipt.storage_reference,
            || self.native_runtime_home_origin(handle, home).map(|_| ()),
            |pod, name| model::owned_pod(pod, &self.config, name, &origin.sandbox_uid),
            model::pod_binding,
            api_error,
            rejected,
            unavailable,
        )
        .await
    }
}

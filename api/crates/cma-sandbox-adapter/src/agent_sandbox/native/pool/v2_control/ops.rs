//! Cached drain, fenced patch, and definition retirement helpers for Warm Pool v2.
use crate::{
    management_observation::delete_live_pool_definition,
    management_target::{
        reconcile_existing_fenced_pool, FencedPoolObservationError, FencedPoolPatchError,
        FencedPoolReconcileError,
    },
    management_target_policy::NamedPoolDeleteError,
};
use kube::{api::DynamicObject, Api};

use super::super::v2_cleanup::retiring_pod_error;
use super::super::v2_trace::PoolReconcileTrace;
use super::super::{
    api_error, model, rejected, unavailable, AgentSandboxConfig, AgentSandboxPools, Result,
};
use super::PoolReconcileSpec;
use cma_sandbox_contract::error::AdapterError;

impl AgentSandboxPools {
    // formal: blocked — Look up and qualify the named definition before fenced foreground deletion. | Kubernetes GET and Layer 3 identity and error mapping | Return false on a provider-confirmed absence and verify ownership before checking deletion state or sending DELETE. | agent_sandbox::pool::reflector_cache_tests::v2_retirement_never_trusts_absence_the_watch_did_not_observe
    pub(super) async fn retire_def(
        &self,
        api: &Api<DynamicObject>,
        name: &str,
        expected_uid: Option<&str>,
        kind: &str,
        config_sha256: &str,
    ) -> Result<bool> {
        let Some(obj) = api.get_opt(name).await.map_err(api_error)? else {
            return Ok(false);
        };
        self.verify_retirement_ownership(&obj, expected_uid, kind, config_sha256)?;
        delete_live_pool_definition(api, name, &obj)
            .await
            .map_err(|error| match error {
                NamedPoolDeleteError::PreconditionFailed => unavailable(&format!(
                    "Kubernetes precondition failed deleting {kind}; retry"
                )),
                NamedPoolDeleteError::Failure(error) => retiring_pod_error(error),
            })
    }

    // formal: blocked — Update the exact original fenced pool after checking baseline identity. | Layer 3 model rendering and typed error conversion | Pass the original configuration and template to the baseline renderer and keep the existing error mapping. | agent_sandbox::pool::reflector_cache_tests::v2_drain_and_retire_uses_watch_cache_with_one_get_and_preserves_fencing
    pub(super) async fn verify_existing_pool_or_patch(
        &self,
        target_config: &AgentSandboxConfig,
        req: &PoolReconcileSpec,
        template: &DynamicObject,
        actual: DynamicObject,
        desired_pool: &DynamicObject,
        trace: &mut PoolReconcileTrace,
        allow_stale_cache_retry: bool,
    ) -> Result<DynamicObject> {
        reconcile_existing_fenced_pool(
            &self.pools,
            actual,
            desired_pool,
            req.fence.op_fence,
            req.target_replicas,
            trace,
            allow_stale_cache_retry,
            |replicas| model::pool(target_config, &req.spec, template, replicas),
        )
        .await
        .map_err(|error| match error {
            FencedPoolReconcileError::Observation(FencedPoolObservationError::Superseded)
            | FencedPoolReconcileError::Missing => AdapterError::NativePoolTargetSuperseded,
            FencedPoolReconcileError::Observation(FencedPoolObservationError::InvalidFence) => {
                AdapterError::NativePoolConfigurationDrift
            }
            FencedPoolReconcileError::Observation(FencedPoolObservationError::InvalidTarget) => {
                rejected("native warm pool has an invalid replica target")
            }
            FencedPoolReconcileError::Render(error) => error,
            FencedPoolReconcileError::Verification(error)
            | FencedPoolReconcileError::Patch(FencedPoolPatchError::Verification(error)) => {
                model::pool_verification_error(error)
            }
            FencedPoolReconcileError::Patch(FencedPoolPatchError::PreconditionFailed) => {
                unavailable("Kubernetes precondition failed patching SandboxWarmPool; retry")
            }
            FencedPoolReconcileError::Patch(FencedPoolPatchError::Replaced) => {
                AdapterError::NativePoolBindingUidMismatch
            }
            FencedPoolReconcileError::Patch(FencedPoolPatchError::Provider(error))
            | FencedPoolReconcileError::Reread(error) => api_error(error),
        })
    }
}

//! Cached drain, fenced patch, and definition retirement helpers for Warm Pool v2.
use cma_sandbox_adapter::{
    management_observation::delete_live_pool_definition,
    management_target::patch_fenced_pool_target,
    management_target_policy::{
        fenced_pool_patch_error_action, fenced_pool_target_action, pool_target_uid_matches,
        FencedPoolPatchErrorAction, FencedPoolTargetAction, NamedPoolDeleteError,
    },
};
use kube::{api::DynamicObject, Api, ResourceExt};

use super::super::v2_cleanup::retiring_pod_error;
use super::super::v2_trace::{PoolReconcileTrace, PoolWriteDecision, ProviderWrite};
use super::super::{
    api_error, management, model, unavailable, AgentSandboxConfig, AgentSandboxPools, Result,
};
use super::PoolReconcileSpec;
use crate::AdapterError;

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

    // formal: blocked — Update the exact original fenced pool after checking baseline identity. | Kubernetes cache, provider GET and PATCH, and typed Layer 3 model verification | Refuse deletion before parsing the fence. Apply the checked target and retry choices and preserve the exact original result and trace. | agent_sandbox::pool::reflector_cache_tests::v2_drain_and_retire_uses_watch_cache_with_one_get_and_preserves_fencing
    pub(super) async fn verify_existing_pool_or_patch(
        &self,
        target_config: &AgentSandboxConfig,
        req: &PoolReconcileSpec,
        template: &DynamicObject,
        mut actual: DynamicObject,
        desired_pool: &DynamicObject,
        trace: &mut PoolReconcileTrace,
        mut allow_stale_cache_retry: bool,
    ) -> Result<DynamicObject> {
        let op_fence = req.fence.op_fence;
        let target_replicas = req.target_replicas;
        loop {
            if let Some(refusal) = PoolWriteDecision::refusal(
                actual.uid(),
                actual.metadata.deletion_timestamp.is_some(),
                op_fence,
                None,
            ) {
                trace.pool = Some(refusal);
                return Err(AdapterError::NativePoolTargetSuperseded);
            }
            let existing_fence = actual
                .annotations()
                .get(model::POOL_OP_FENCE_ANNOTATION)
                .map(|raw| {
                    raw.parse::<u64>()
                        .map_err(|_| AdapterError::NativePoolConfigurationDrift)
                })
                .transpose()?;
            // Refuse a stale operation fence before issuing any Kubernetes writes.
            if let Some(refusal) =
                PoolWriteDecision::refusal(actual.uid(), false, op_fence, existing_fence)
            {
                trace.pool = Some(refusal);
                return Err(AdapterError::NativePoolTargetSuperseded);
            }
            let existing_replicas = management::target(&actual)?;
            let baseline = model::pool(target_config, &req.spec, template, existing_replicas)?;
            model::verify(&actual, &baseline)?;

            let pool_name = actual.name_any();
            match fenced_pool_target_action(
                existing_replicas,
                target_replicas,
                existing_fence,
                op_fence,
                allow_stale_cache_retry,
            ) {
                FencedPoolTargetAction::Reread => {}
                FencedPoolTargetAction::Keep => {
                    trace.pool = Some(PoolWriteDecision::Unchanged {
                        pool_uid: actual.uid(),
                    });
                    return Ok(actual);
                }
                FencedPoolTargetAction::Patch => {
                    let actual_uid = actual.uid();
                    let actual_rv = actual.resource_version();
                    trace.writes_attempted.push(ProviderWrite::PoolPatch);
                    let error = match patch_fenced_pool_target(
                        &self.pools,
                        &pool_name,
                        actual_uid.as_deref(),
                        actual_rv.as_deref(),
                        op_fence,
                        target_replicas,
                    )
                    .await
                    {
                        Ok(updated) => {
                            return finish_pool_patch(
                                updated,
                                actual_uid.as_deref(),
                                desired_pool,
                                trace,
                            );
                        }
                        Err(error) => error,
                    };
                    let status = match &error {
                        kube::Error::Api(status) => Some(status.code),
                        _ => None,
                    };
                    match fenced_pool_patch_error_action(status, allow_stale_cache_retry) {
                        FencedPoolPatchErrorAction::Reread => {}
                        FencedPoolPatchErrorAction::PreconditionFailed => {
                            return Err(unavailable(
                                "Kubernetes precondition failed patching SandboxWarmPool; retry",
                            ));
                        }
                        FencedPoolPatchErrorAction::ProviderError => return Err(api_error(error)),
                    }
                }
            }

            // Either a lagged Watch observation or a rejected cached PATCH needs one live GET.
            allow_stale_cache_retry = false;
            let Some(fresh) = self.pools.get_opt(&pool_name).await.map_err(api_error)? else {
                return Err(AdapterError::NativePoolTargetSuperseded);
            };
            actual = fresh;
        }
    }
}

// formal: blocked — Verify the same pool returned by the PATCH before recording the write. | Kubernetes UID projection and typed Layer 3 model verification | A replaced pool refuses before spec verification. | agent_sandbox::pool::reflector_cache_tests::v2_drain_and_retire_uses_watch_cache_with_one_get_and_preserves_fencing
fn finish_pool_patch(
    updated: DynamicObject,
    expected_uid: Option<&str>,
    desired_pool: &DynamicObject,
    trace: &mut PoolReconcileTrace,
) -> Result<DynamicObject> {
    if !pool_target_uid_matches(expected_uid, updated.metadata.uid.as_deref()) {
        return Err(AdapterError::NativePoolBindingUidMismatch);
    }
    model::verify(&updated, desired_pool)?;
    trace.pool = Some(PoolWriteDecision::Written {
        pool_uid: updated.uid(),
    });
    Ok(updated)
}

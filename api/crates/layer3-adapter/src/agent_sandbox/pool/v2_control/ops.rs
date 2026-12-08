//! Cached drain, fenced patch, and definition retirement helpers for Warm Pool v2.
use kube::api::{DynamicObject, Patch, PatchParams};
use kube::{Api, ResourceExt};
use serde_json::json;

use super::super::super::watch_read;
use super::super::v2_cleanup::foreground_delete_params;
use super::super::v2_trace::{PoolReconcileTrace, PoolWriteDecision, ProviderWrite};
use super::super::{
    api_error, management, model, unavailable, AgentSandboxConfig, AgentSandboxPools, Result,
};
use super::PoolReconcileSpec;
use crate::AdapterError;

impl AgentSandboxPools {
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
        if obj.metadata.deletion_timestamp.is_some() {
            return Ok(true);
        }
        match api.delete(name, &foreground_delete_params(&obj)?).await {
            Ok(_) => Ok(true),
            Err(kube::Error::Api(err)) if err.code == 404 => Ok(false),
            Err(kube::Error::Api(err)) if err.code == 412 => Err(unavailable(&format!(
                "Kubernetes precondition failed deleting {kind}; retry"
            ))),
            Err(err) => Err(api_error(err)),
        }
    }

    async fn patch_pool(
        &self,
        pool_name: &str,
        uid: Option<&str>,
        rv: Option<&str>,
        op_fence: u64,
        replicas: u32,
        trace: &mut PoolReconcileTrace,
    ) -> std::result::Result<DynamicObject, kube::Error> {
        let patch = json!({
            "metadata": {
                "uid": uid,
                "resourceVersion": rv,
                "annotations": {
                    model::POOL_OP_FENCE_ANNOTATION: op_fence.to_string(),
                }
            },
            "spec": {
                "replicas": replicas,
            }
        });
        trace.writes_attempted.push(ProviderWrite::PoolPatch);
        self.pools
            .patch(pool_name, &PatchParams::default(), &Patch::Merge(patch))
            .await
    }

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
            if actual.metadata.deletion_timestamp.is_some() {
                trace.pool = Some(PoolWriteDecision::RefusedDeleting {
                    pool_uid: actual.uid(),
                });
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
            if let Some(observed_fence) = existing_fence.filter(|current| *current > op_fence) {
                trace.pool = Some(PoolWriteDecision::RefusedStaleFence {
                    pool_uid: actual.uid(),
                    held_fence: op_fence,
                    observed_fence,
                });
                return Err(AdapterError::NativePoolTargetSuperseded);
            }
            let existing_replicas = management::target(&actual)?;
            let baseline = model::pool(target_config, &req.spec, template, existing_replicas)?;
            model::verify(&actual, &baseline)?;

            let pool_name = actual.name_any();
            let use_watch = self.has_reflector();
            if existing_replicas == target_replicas
                && existing_fence.is_some_and(|current| current <= op_fence)
            {
                // A lagged Watch entry with an older fence can hide a concurrent higher fence or
                // deletionTimestamp; confirm with one live read before declaring Unchanged.
                if allow_stale_cache_retry && existing_fence != Some(op_fence) {
                    allow_stale_cache_retry = false;
                    let Some(fresh) = watch_read::get_opt(&self.pools, &pool_name, use_watch)
                        .await
                        .map_err(api_error)?
                    else {
                        return Err(AdapterError::NativePoolTargetSuperseded);
                    };
                    actual = fresh;
                    continue;
                }
                trace.pool = Some(PoolWriteDecision::Unchanged {
                    pool_uid: actual.uid(),
                });
                return Ok(actual);
            }

            let actual_uid = actual.uid();
            let actual_rv = actual.resource_version();
            let updated = match self
                .patch_pool(
                    &pool_name,
                    actual_uid.as_deref(),
                    actual_rv.as_deref(),
                    op_fence,
                    target_replicas,
                    trace,
                )
                .await
            {
                Ok(updated) => updated,
                Err(kube::Error::Api(err))
                    if allow_stale_cache_retry && matches!(err.code, 404 | 409 | 412) =>
                {
                    allow_stale_cache_retry = false;
                    let Some(fresh) = watch_read::get_opt(&self.pools, &pool_name, use_watch)
                        .await
                        .map_err(api_error)?
                    else {
                        return Err(AdapterError::NativePoolTargetSuperseded);
                    };
                    actual = fresh;
                    continue;
                }
                Err(kube::Error::Api(err)) if err.code == 412 => {
                    return Err(unavailable(
                        "Kubernetes precondition failed patching SandboxWarmPool; retry",
                    ));
                }
                Err(err) => return Err(api_error(err)),
            };
            return finish_pool_patch(updated, actual_uid.as_deref(), desired_pool, trace);
        }
    }
}

fn finish_pool_patch(
    updated: DynamicObject,
    expected_uid: Option<&str>,
    desired_pool: &DynamicObject,
    trace: &mut PoolReconcileTrace,
) -> Result<DynamicObject> {
    if updated.uid().as_deref() != expected_uid {
        return Err(AdapterError::NativePoolBindingUidMismatch);
    }
    model::verify(&updated, desired_pool)?;
    trace.pool = Some(PoolWriteDecision::Written {
        pool_uid: updated.uid(),
    });
    Ok(updated)
}

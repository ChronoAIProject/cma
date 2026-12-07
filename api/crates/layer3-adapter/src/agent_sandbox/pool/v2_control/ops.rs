//! Cached drain, fenced patch, and definition retirement helpers for Warm Pool v2.
use kube::api::{DynamicObject, Patch, PatchParams};
use kube::{Api, ResourceExt};
use serde_json::json;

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

    pub(super) async fn try_cached_drain_v2(
        &self,
        target_config: &AgentSandboxConfig,
        req: &PoolReconcileSpec,
        desired_template: &DynamicObject,
        trace: &mut PoolReconcileTrace,
    ) -> Result<Option<(DynamicObject, DynamicObject)>> {
        if req.target_replicas != 0 {
            return Ok(None);
        }
        let Some(cached) = self
            .reflector
            .as_deref()
            .filter(|cache| cache.is_synced())
            .and_then(|cache| cache.get_pool(&req.config_sha256))
            .filter(|view| {
                !view.deleting
                    && !view.template_deleting
                    && view.status.binding.spec == req.spec
                    && view.status.binding.pod_policy == req.pod_policy
                    && view.status.binding.name == model::pool_name(&req.config_sha256)
                    && view.status.binding.template_name == desired_template.name_any()
                    && !view.status.binding.uid.is_empty()
                    && !view.status.binding.template_uid.is_empty()
                    && !view.pool_resource_version.is_empty()
            })
        else {
            return Ok(None);
        };
        if let Some(observed_fence) = cached
            .op_fence
            .filter(|current| *current > req.fence.op_fence)
        {
            trace.pool = Some(PoolWriteDecision::RefusedStaleFence {
                pool_uid: Some(cached.status.binding.uid),
                held_fence: req.fence.op_fence,
                observed_fence,
            });
            return Err(AdapterError::NativePoolTargetSuperseded);
        }
        let mut template = desired_template.clone();
        template.metadata.uid = Some(cached.status.binding.template_uid.clone());
        let desired_pool =
            model::pool_with_fence(target_config, &req.spec, &template, 0, req.fence.op_fence)?;
        let pool_name = desired_pool.name_any();
        if cached.status.desired_replicas > 0 {
            let uid = cached.status.binding.uid.as_str();
            let rv = cached.pool_resource_version.as_str();
            match self
                .patch_pool(
                    &pool_name,
                    Some(uid),
                    Some(rv),
                    req.fence.op_fence,
                    0,
                    trace,
                )
                .await
            {
                Ok(updated) => {
                    return Ok(Some((
                        template,
                        finish_pool_patch(updated, Some(uid), &desired_pool, trace)?,
                    )));
                }
                Err(kube::Error::Api(err)) if matches!(err.code, 404 | 409 | 412) => {}
                Err(err) => return Err(api_error(err)),
            }
        }
        let Some(existing) = self.pools.get_opt(&pool_name).await.map_err(api_error)? else {
            return Ok(None);
        };
        let pool = self
            .verify_existing_pool_or_patch(
                target_config,
                req,
                &template,
                existing,
                &desired_pool,
                trace,
            )
            .await?;
        Ok(Some((template, pool)))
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
        actual: DynamicObject,
        desired_pool: &DynamicObject,
        trace: &mut PoolReconcileTrace,
    ) -> Result<DynamicObject> {
        let op_fence = req.fence.op_fence;
        let target_replicas = req.target_replicas;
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

        if existing_fence.is_some_and(|current| current <= op_fence)
            && existing_replicas == target_replicas
        {
            trace.pool = Some(PoolWriteDecision::Unchanged {
                pool_uid: actual.uid(),
            });
            return Ok(actual);
        }

        let actual_uid = actual.uid();
        let actual_rv = actual.resource_version();
        let updated = match self
            .patch_pool(
                &actual.name_any(),
                actual_uid.as_deref(),
                actual_rv.as_deref(),
                op_fence,
                target_replicas,
                trace,
            )
            .await
        {
            Ok(updated) => updated,
            Err(kube::Error::Api(err)) if err.code == 412 => {
                return Err(unavailable(
                    "Kubernetes precondition failed patching SandboxWarmPool; retry",
                ));
            }
            Err(err) => return Err(api_error(err)),
        };
        finish_pool_patch(updated, actual_uid.as_deref(), desired_pool, trace)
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

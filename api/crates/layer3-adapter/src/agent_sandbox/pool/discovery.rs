//! Pool discovery and per-pool isolation for bounded inventory reads.
use kube::{api::DynamicObject, ResourceExt};

use super::{
    api_error,
    management::{binding, status, target, Definition},
    model, rejected, AgentSandboxConfig, AgentSandboxPools, NativePoolSpec, NativePoolStatus,
    Result, DEFINITION_ANNOTATION,
};

impl AgentSandboxPools {
    /// Discover one pool during a deployment inventory scan. Kubernetes API
    /// failures still abort the scan, while individual terminating, broken,
    /// drifted or template-missing pools are isolated so healthy pools remain
    /// visible and operable.
    pub(super) async fn discover_for_inventory(
        &self,
        pool: &DynamicObject,
    ) -> Result<Option<NativePoolStatus>> {
        if pool.metadata.deletion_timestamp.is_some() {
            tracing::warn!(
                pool = %pool.name_any(),
                "skipping terminating native warm pool in inventory"
            );
            return Ok(None);
        }
        let (config, spec, desired) = match parse_pool_definition(&self.config, pool) {
            Ok(parsed) => parsed,
            Err(error) => {
                tracing::warn!(
                    pool = %pool.name_any(),
                    %error,
                    "skipping invalid native warm pool in inventory"
                );
                return Ok(None);
            }
        };
        let template = self
            .templates
            .get_opt(&desired.name_any())
            .await
            .map_err(api_error)?;
        match verify_discovered(&config, &spec, &desired, template, pool) {
            Ok(status) => Ok(Some(status)),
            Err(error) => {
                tracing::warn!(
                    pool = %pool.name_any(),
                    %error,
                    "skipping unhealthy native warm pool in inventory"
                );
                Ok(None)
            }
        }
    }

    pub(super) async fn discover(&self, pool: &DynamicObject) -> Result<NativePoolStatus> {
        let (config, spec, desired) = parse_pool_definition(&self.config, pool)?;
        let template = self
            .templates
            .get_opt(&desired.name_any())
            .await
            .map_err(api_error)?;
        verify_discovered(&config, &spec, &desired, template, pool)
    }
}

fn parse_pool_definition(
    base: &AgentSandboxConfig,
    pool: &DynamicObject,
) -> Result<(AgentSandboxConfig, NativePoolSpec, DynamicObject)> {
    let (config, spec) = decode_pool_definition(base, pool)?;
    let desired = model::template(&config, &spec)?;
    Ok((config, spec, desired))
}

pub(super) fn decode_pool_definition(
    base: &AgentSandboxConfig,
    pool: &DynamicObject,
) -> Result<(AgentSandboxConfig, NativePoolSpec)> {
    let encoded = pool
        .annotations()
        .get(DEFINITION_ANNOTATION)
        .filter(|v| v.len() <= 128 * 1024)
        .ok_or_else(|| rejected("native pool definition is missing or exceeds its bound"))?;
    let definition: Definition =
        serde_json::from_str(encoded).map_err(|_| rejected("native pool definition is invalid"))?;
    let config = AgentSandboxConfig {
        runtime_class: definition.pod_policy.runtime_class,
        service_account: definition.pod_policy.service_account,
        image_pull_secrets: definition.pod_policy.image_pull_secrets,
        template_network_policy: definition.pod_policy.template_network_policy,
        template_fs_group_change_policy: definition.pod_policy.fs_group_change_policy,
        ..base.clone()
    };
    Ok((config, definition.spec))
}

/// Pure in-memory pool/template verification used by `PoolReflectorCache` (0 HTTP calls).
/// Accepts Warm Pool v2 static-NetPol templates as well as historical templates during rollout.
pub(super) fn verify_cached_pool(
    base: &AgentSandboxConfig,
    pool: &DynamicObject,
    template: Option<&DynamicObject>,
) -> Result<NativePoolStatus> {
    let (config, spec) = decode_pool_definition(base, pool)?;
    let desired_v2 = model::template_v2(&config, &spec)?;
    let Some(template) = template else {
        return Err(crate::AdapterError::NativePoolDefinitionAbsent {
            pool: false,
            template: true,
        });
    };
    let mut normalized_pool = pool.clone();
    normalized_pool.metadata.deletion_timestamp = None;
    let mut normalized_template = template.clone();
    normalized_template.metadata.deletion_timestamp = None;
    let desired_template = if model::verify(&normalized_template, &desired_v2).is_ok() {
        desired_v2
    } else {
        let legacy = model::template(&config, &spec)?;
        model::verify(&normalized_template, &legacy)?;
        legacy
    };
    let desired_pool = model::pool(&config, &spec, &normalized_template, target(pool)?)?;
    model::verify_identity(&normalized_pool, &desired_pool)?;
    AgentSandboxPools::verify_pool_specs(
        &normalized_template,
        &desired_template,
        &normalized_pool,
        &desired_pool,
    )?;
    status(binding(&config, &spec, &normalized_template, pool)?, pool)
}

fn verify_discovered(
    config: &AgentSandboxConfig,
    spec: &NativePoolSpec,
    desired: &DynamicObject,
    template: Option<DynamicObject>,
    pool: &DynamicObject,
) -> Result<NativePoolStatus> {
    let Some(template) = template else {
        let uid = pool
            .annotations()
            .get("cma/pool-template-uid")
            .filter(|uid| !uid.is_empty())
            .ok_or_else(|| rejected("native pool template identity is missing"))?;
        let mut expected = desired.clone();
        expected.metadata.uid = Some(uid.clone());
        let desired_pool = model::pool(config, spec, &expected, target(pool)?)?;
        model::verify_identity(pool, &desired_pool)?;
        model::verify_spec(pool, &desired_pool)?;
        return Err(crate::AdapterError::NativePoolDefinitionAbsent {
            pool: false,
            template: true,
        });
    };
    model::verify_identity(&template, desired)?;
    let desired_pool = model::pool(config, spec, &template, target(pool)?)?;
    model::verify_identity(pool, &desired_pool)?;
    AgentSandboxPools::verify_pool_specs(&template, desired, pool, &desired_pool)?;
    status(binding(config, spec, &template, pool)?, pool)
}

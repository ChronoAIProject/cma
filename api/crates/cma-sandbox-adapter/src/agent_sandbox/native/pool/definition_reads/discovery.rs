//! Pool discovery and per-pool isolation for bounded inventory reads.
use crate::{
    discovery_policy::{cached_template, discovery_template_uid},
    management_definition::{
        decode_pool_definition as decode_definition, NativePoolDefinition, PoolDefinitionError,
    },
    management_inventory::discover_pool_inventory_row,
    management_inventory_policy::PoolInventoryRow,
};
use kube::{api::DynamicObject, ResourceExt};

use super::{
    api_error,
    management::{binding, status, target},
    model, rejected, AgentSandboxConfig, AgentSandboxPools, NativePoolSpec, NativePoolStatus,
    Result, DEFINITION_ANNOTATION,
};

impl AgentSandboxPools {
    /// Discover one pool during a deployment inventory scan. Kubernetes API
    /// failures still abort the scan, while individual terminating, broken,
    /// drifted or template-missing pools are isolated so healthy pools remain
    /// visible and operable.
    // formal: blocked — Preserve the live inventory row and provider error types. | Kubernetes GET and typed pool reconstruction | Pass the original row and rendered template through Adapter and preserve the original provider failure. | agent_sandbox::native::pool::inventory_resilience_tests::inventory_returns_healthy_pools_when_another_pool_is_terminating_missing_template_or_drifted
    pub(super) async fn discover_for_inventory(
        &self,
        pool: &DynamicObject,
    ) -> Result<Option<NativePoolStatus>> {
        match discover_pool_inventory_row(
            &self.templates,
            pool,
            |pool| {
                parse_pool_definition(&self.config, pool)
                    .map(|(config, spec, desired)| ((config, spec), desired))
            },
            |(config, spec), desired, template, pool| {
                verify_discovered(&config, &spec, desired, template, pool)
            },
        )
        .await
        .map_err(api_error)?
        {
            PoolInventoryRow::Include(status) => Ok(Some(status)),
            PoolInventoryRow::Terminating => {
                tracing::warn!(pool = %pool.name_any(), "skipping terminating native warm pool in inventory");
                Ok(None)
            }
            PoolInventoryRow::Invalid(error) => {
                tracing::warn!(pool = %pool.name_any(), %error, "skipping invalid native warm pool in inventory");
                Ok(None)
            }
            PoolInventoryRow::Skip(error) => {
                tracing::warn!(pool = %pool.name_any(), %error, "skipping unhealthy native warm pool in inventory");
                Ok(None)
            }
        }
    }

    // formal: blocked — Reconstruct the recorded definition and read only its named template. | Kubernetes named GET and typed rendering | Keep parsing before the provider read and return its original error. | agent_sandbox::native::pool::management_tests::discovery_refuses_metadata_spec_readiness_or_template_identity_drift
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

// formal: blocked — Decode the recorded definition before rendering the original template. | Serde JSON and Kubernetes object rendering | Pass the decoded specification and retained Pod defaults into the renderer. | agent_sandbox::native::pool::management_tests::discovery_refuses_metadata_spec_readiness_or_template_identity_drift
fn parse_pool_definition(
    base: &AgentSandboxConfig,
    pool: &DynamicObject,
) -> Result<(AgentSandboxConfig, NativePoolSpec, DynamicObject)> {
    let (config, spec) = decode_pool_definition(base, pool)?;
    let desired = model::template(&config, &spec)?;
    Ok((config, spec, desired))
}

// formal: blocked — Rebuild configuration from the exact retained pool definition. | Kubernetes annotations and Serde JSON | Preserve the missing, oversized and malformed refusals before applying the recorded Pod defaults. | agent_sandbox::native::pool::management_tests::discovery_refuses_metadata_spec_readiness_or_template_identity_drift
pub(super) fn decode_pool_definition(
    base: &AgentSandboxConfig,
    pool: &DynamicObject,
) -> Result<(AgentSandboxConfig, NativePoolSpec)> {
    let encoded = pool
        .annotations()
        .get(DEFINITION_ANNOTATION)
        .map(String::as_str);
    let definition: NativePoolDefinition<
        NativePoolSpec,
        super::super::NativeTemplateNetworkPolicy,
    > = decode_definition(encoded).map_err(|error| match error {
        PoolDefinitionError::MissingOrOversized => {
            rejected("native pool definition is missing or exceeds its bound")
        }
        PoolDefinitionError::Malformed => rejected("native pool definition is invalid"),
    })?;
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
/// Only verified v2 templates can supply a current binding.
// formal: blocked — Verify the original cached pool and its actual template before using its binding. | Kubernetes metadata and typed specification verification | Use cached_template on the original lookup and normalize only the verification copies. | agent_sandbox::native::pool::reflector_cache_tests::only_v2_templates_supply_current_bindings_but_all_identities_stay_visible
pub(super) fn verify_cached_pool(
    base: &AgentSandboxConfig,
    pool: &DynamicObject,
    template: Option<&DynamicObject>,
) -> Result<NativePoolStatus> {
    let (config, spec) = decode_pool_definition(base, pool)?;
    let desired_v2 = model::template_v2(&config, &spec)?;
    let template = cached_template(template).map_err(|()| {
        cma_sandbox_contract::error::AdapterError::NativePoolDefinitionAbsent {
            pool: false,
            template: true,
        }
    })?;
    let mut normalized_pool = pool.clone();
    normalized_pool.metadata.deletion_timestamp = None;
    // Termination affects admission, while the verified definition still supplies replica observations.
    let mut normalized_template = template.clone();
    normalized_template.metadata.deletion_timestamp = None;
    model::verify_identity(&normalized_template, &desired_v2)?;
    let desired_pool = model::pool(&config, &spec, &normalized_template, target(pool)?)?;
    model::verify_identity(&normalized_pool, &desired_pool)?;
    AgentSandboxPools::verify_pool_specs(
        &normalized_template,
        &desired_v2,
        &normalized_pool,
        &desired_pool,
    )?;
    status(binding(&config, &spec, template, pool)?, pool)
}

// formal: blocked — Verify the original discovered template or reconstruct expected pool identity from its recorded UID. | Kubernetes annotations and typed identity and specification verification | A missing or empty recorded UID refuses reconstruction, and a verified missing template keeps the original absence flags. | agent_sandbox::native::pool::management_tests::discovery_keeps_missing_template_uid_and_identity_refusals_distinct
fn verify_discovered(
    config: &AgentSandboxConfig,
    spec: &NativePoolSpec,
    desired: &DynamicObject,
    template: Option<DynamicObject>,
    pool: &DynamicObject,
) -> Result<NativePoolStatus> {
    let Some(template) = template else {
        let uid = discovery_template_uid(
            pool.annotations().get("cma/pool-template-uid").map(String::as_str),
        )
        .ok_or_else(|| rejected("native pool template identity is missing"))?;
        let mut expected = desired.clone();
        expected.metadata.uid = Some(uid.to_owned());
        let desired_pool = model::pool(config, spec, &expected, target(pool)?)?;
        model::verify_identity(pool, &desired_pool)?;
        model::verify_spec(pool, &desired_pool)?;
        return Err(cma_sandbox_contract::error::AdapterError::NativePoolDefinitionAbsent {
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

use super::{api_error, model, rejected, AgentSandboxPools, NativePoolBinding, Result};
use crate::{
    discovery_policy::{bound_definition_route, BoundDefinitionRoute},
    management_observation::{
        read_bound_pool_definitions, BoundPoolDefinitions, BoundPoolReadError,
    },
    management_plan_policy::pool_retained_binding_matches,
    management_target::pool_retirement_markers,
    management_target_policy::pool_admission_is_open,
};
use kube::{api::DynamicObject, ResourceExt};

// formal: blocked — Preserve admission for the original pool only while it is open. | Kubernetes retirement annotations and Adapter pool_admission_is_open | Read both marker presences and retain the original refusal. | agent_sandbox::native::pool::tests::pool_can_scale_to_zero_after_seed_retirement_but_cannot_allocate_new_claims
pub(super) fn admitting(pool: &DynamicObject) -> Result<()> {
    let (retiring, cold_retiring) = pool_retirement_markers(pool);
    if !pool_admission_is_open(retiring, cold_retiring) {
        return Err(rejected(
            "native pool is retiring and refuses new admission",
        ));
    }
    Ok(())
}

impl AgentSandboxPools {
    /// Verify explicit template policy for an already-claimed home. Once a
    /// retiring `SandboxWarmPool` is orphan-deleted to drain unused spares,
    /// retained homes still validate the original `SandboxTemplate` (and still
    /// fail closed if the pool exists with a replaced UID or drifted spec).
    // formal: blocked — Verify the actual retained template with or without its pool. | Kubernetes definitions and typed spec verification | Only this retained-Home path admits a surviving template by itself. | agent_sandbox::native::pool::policy_read_tests::retained_template_and_admission_use_distinct_absence_routes
    pub(super) async fn bound_template_policy(&self, binding: &NativePoolBinding) -> Result<()> {
        let (desired, BoundPoolDefinitions { template, pool }) =
            self.load_bound_definitions(binding).await?;
        match bound_definition_route(template, pool, false) {
            BoundDefinitionRoute::Pair(template, (pool, desired_pool)) => {
                Self::verify_pool_specs(&template, &desired, &pool, &desired_pool)?;
                Ok(())
            }
            BoundDefinitionRoute::TemplateOnly(template) => model::verify_spec(&template, &desired),
            BoundDefinitionRoute::Absent { pool, template } => {
                Err(cma_sandbox_contract::error::AdapterError::NativePoolDefinitionAbsent { pool, template })
            }
        }
    }

    // formal: blocked — Verify both original definitions and preserve their absence flags. | Kubernetes reads and typed original object verification | Require the original template and pool before returning either object for resize or admission. | agent_sandbox::native::pool::management_tests::recorded_pool_definition_absence_checks_surviving_identity
    pub(super) async fn bound_resources(
        &self,
        binding: &NativePoolBinding,
    ) -> Result<(DynamicObject, DynamicObject)> {
        let (desired, BoundPoolDefinitions { template, pool }) =
            self.load_bound_definitions(binding).await?;
        match bound_definition_route(template, pool, true) {
            BoundDefinitionRoute::Pair(template, (pool, desired_pool)) => {
                Self::verify_pool_specs(&template, &desired, &pool, &desired_pool)?;
                Ok((template, pool))
            }
            BoundDefinitionRoute::TemplateOnly(_) => {
                Err(cma_sandbox_contract::error::AdapterError::NativePoolDefinitionAbsent {
                    pool: true,
                    template: false,
                })
            }
            BoundDefinitionRoute::Absent { pool, template } => {
                Err(cma_sandbox_contract::error::AdapterError::NativePoolDefinitionAbsent { pool, template })
            }
        }
    }

    // formal: blocked — Read original definitions only after qualifying the retained binding. | Kubernetes named reads and resource reconstruction | Preserve both UID checks and the original provider and retirement order. | agent_sandbox::native::pool::management_tests::resize_never_recreates_missing_or_replaced_pool_or_template
    async fn load_bound_definitions(
        &self,
        binding: &NativePoolBinding,
    ) -> Result<(DynamicObject, BoundPoolDefinitions)> {
        let config = model::binding_config(&self.config, binding);
        let desired = model::template(&config, &binding.spec)?;
        let digest = model::digest(&config, &binding.spec)?;
        if !pool_retained_binding_matches(
            (
                &binding.config_sha256,
                &binding.template_name,
                &binding.name,
            ),
            (&digest, &desired.name_any(), &model::pool_name(&digest)),
            (&binding.template_uid, &binding.uid),
        ) {
            return Err(rejected("native pool binding has another configuration"));
        }
        let observed = read_bound_pool_definitions(
            &self.templates,
            &self.pools,
            (&binding.template_name, &binding.template_uid),
            (&binding.name, &binding.uid),
            &desired,
            |template, replicas| model::pool(&config, &binding.spec, template, replicas),
        )
        .await
        .map_err(bound_pool_read_error)?;
        Ok((desired, observed))
    }
}

// formal: blocked — Preserve the original bound-resource refusals. | Kubernetes and Layer 3 typed errors | Convert each original provider error once and preserve the rendered definition error. | agent_sandbox::native::pool::policy_read_tests::policy_binding_preserves_template_identity_and_pool_authority_errors
fn bound_pool_read_error(error: BoundPoolReadError<cma_sandbox_contract::error::AdapterError>) -> cma_sandbox_contract::error::AdapterError {
    match error {
        BoundPoolReadError::Provider(error) => api_error(error),
        BoundPoolReadError::Replaced => cma_sandbox_contract::error::AdapterError::NativePoolBindingUidMismatch,
        BoundPoolReadError::Verification(error) => model::pool_verification_error(error),
        BoundPoolReadError::InvalidTarget => {
            rejected("native warm pool has an invalid replica target")
        }
        BoundPoolReadError::Retiring => {
            rejected("native pool is retiring and refuses new admission")
        }
        BoundPoolReadError::Render(error) => error,
    }
}

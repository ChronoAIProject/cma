use super::{
    api_error, management::target, model, rejected, AgentSandboxPools, NativePoolBinding, Result,
};
use cma_sandbox_adapter::{
    management_plan_policy::pool_retained_binding_matches,
    management_target::pool_retirement_markers,
    management_target_policy::{pool_admission_is_open, pool_target_uid_matches},
};
use kube::{api::DynamicObject, ResourceExt};

// formal: blocked — Preserve admission for the original pool only while it is open. | Kubernetes retirement annotations and Adapter pool_admission_is_open | Read both marker presences and retain the original refusal. | agent_sandbox::pool::tests::pool_can_scale_to_zero_after_seed_retirement_but_cannot_allocate_new_claims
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
    pub(super) async fn bound_resources(
        &self,
        binding: &NativePoolBinding,
    ) -> Result<(DynamicObject, DynamicObject)> {
        self.bound_resources_with(binding, |_| Ok(())).await
    }

    /// Verify explicit template policy for an already-claimed home. Once a
    /// retiring `SandboxWarmPool` is orphan-deleted to drain unused spares,
    /// retained homes still validate the original `SandboxTemplate` (and still
    /// fail closed if the pool exists with a replaced UID or drifted spec).
    pub(super) async fn bound_template_policy(&self, binding: &NativePoolBinding) -> Result<()> {
        let (desired, template, pool, desired_pool) =
            self.load_bound_definitions(binding, |_| Ok(())).await?;
        match (template, pool, desired_pool) {
            (Some(template), Some(pool), Some(desired_pool)) => {
                Self::verify_pool_specs(&template, &desired, &pool, &desired_pool)?;
                Ok(())
            }
            (Some(template), None, None) => model::verify_spec(&template, &desired),
            (template, pool, _) => Err(crate::AdapterError::NativePoolDefinitionAbsent {
                pool: pool.is_none(),
                template: template.is_none(),
            }),
        }
    }

    pub(super) async fn bound_resources_with(
        &self,
        binding: &NativePoolBinding,
        authority: impl FnOnce(&DynamicObject) -> Result<()>,
    ) -> Result<(DynamicObject, DynamicObject)> {
        let (desired, template, pool, desired_pool) =
            self.load_bound_definitions(binding, authority).await?;
        match (template, pool, desired_pool) {
            (Some(template), Some(pool), Some(desired_pool)) => {
                Self::verify_pool_specs(&template, &desired, &pool, &desired_pool)?;
                Ok((template, pool))
            }
            (template, pool, _) => Err(crate::AdapterError::NativePoolDefinitionAbsent {
                pool: pool.is_none(),
                template: template.is_none(),
            }),
        }
    }

    // formal: blocked — Read original definitions only after qualifying the retained binding. | Kubernetes reads, resource reconstruction and caller authority | Preserve both UID checks and the original provider and retirement order. | agent_sandbox::pool::management_tests::resize_never_recreates_missing_or_replaced_pool_or_template
    async fn load_bound_definitions(
        &self,
        binding: &NativePoolBinding,
        authority: impl FnOnce(&DynamicObject) -> Result<()>,
    ) -> Result<(
        DynamicObject,
        Option<DynamicObject>,
        Option<DynamicObject>,
        Option<DynamicObject>,
    )> {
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
        let (template, pool) = tokio::join!(
            self.templates.get_opt(&binding.template_name),
            self.pools.get_opt(&binding.name),
        );
        let template = template.map_err(api_error)?;
        if let Some(template) = &template {
            if !pool_target_uid_matches(Some(&binding.template_uid), template.uid().as_deref()) {
                return Err(crate::AdapterError::NativePoolBindingUidMismatch);
            }
            model::verify_identity(template, &desired)?;
        }
        let pool = pool.map_err(api_error)?;
        // The persisted template UID is sufficient to reconstruct the expected
        // pool identity for a read-only comparison when the original is absent.
        // It cannot be used to create a replacement or admit a claim.
        let mut expected_template = desired.clone();
        expected_template.metadata.uid = Some(binding.template_uid.clone());
        let desired_pool = if let Some(pool) = &pool {
            if !pool_target_uid_matches(Some(&binding.uid), pool.uid().as_deref()) {
                return Err(crate::AdapterError::NativePoolBindingUidMismatch);
            }
            let desired_pool =
                model::pool(&config, &binding.spec, &expected_template, target(pool)?)?;
            model::verify_identity(pool, &desired_pool)?;
            authority(pool)?;
            if template.is_none() {
                admitting(pool)?;
            }
            Some(desired_pool)
        } else {
            None
        };
        Ok((desired, template, pool, desired_pool))
    }
}

use super::{
    api_error, management::target, model, rejected, AgentSandboxPools, NativePoolBinding, Result,
};
use kube::{api::DynamicObject, ResourceExt};

/// Retirement markers written by the retired v1 controllers on historical pools.
const RETIRING: &str = "cma/native-pool-retiring";
const COLD_RETIRING: &str = "cma/native-cold-pool-retiring";

pub(super) fn admitting(pool: &DynamicObject) -> Result<()> {
    if pool.annotations().contains_key(RETIRING) || pool.annotations().contains_key(COLD_RETIRING) {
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
        if binding.config_sha256 != model::digest(&config, &binding.spec)?
            || binding.template_name != desired.name_any()
            || binding.name != model::pool_name(&binding.config_sha256)
            || binding.template_uid.is_empty()
            || binding.uid.is_empty()
        {
            return Err(rejected("native pool binding has another configuration"));
        }
        let use_watch = self.has_reflector();
        let (template, pool) = tokio::join!(
            crate::agent_sandbox::watch_read::get_opt(
                &self.templates,
                &binding.template_name,
                use_watch,
            ),
            crate::agent_sandbox::watch_read::get_opt(&self.pools, &binding.name, use_watch),
        );
        let template = template.map_err(api_error)?;
        if let Some(template) = &template {
            if template.uid().as_deref() != Some(&binding.template_uid) {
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
            if pool.uid().as_deref() != Some(&binding.uid) {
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

//! Definition retirement preserves every retained Claim, Sandbox and PVC.
use kube::{
    api::{DeleteParams, DynamicObject, Patch, PatchParams, Preconditions, PropagationPolicy},
    Api, ResourceExt,
};
use serde_json::json;

use super::{
    api_error, cold_mutation, management, model, rejected, AgentSandboxPools,
    ColdPoolMutationGuard, ColdPoolOperation, NativePoolBinding, NativePoolConfiguration,
    NativePoolRetirement, Result, API_VERSION, DIGEST_ANNOTATION, OWNER_LABEL,
};
use crate::{AdapterError, HomeVolumeAttachment};

pub(super) const RETIRING: &str = "cma/native-pool-retiring";

pub(super) fn admitting(pool: &DynamicObject) -> Result<()> {
    if pool.annotations().contains_key(RETIRING)
        || pool
            .annotations()
            .contains_key(super::cold_retirement::RETIRING)
    {
        return Err(rejected(
            "native pool is retiring and refuses new admission",
        ));
    }
    Ok(())
}

impl AgentSandboxPools {
    /// The caller first persists its retirement state under the durable lease.
    /// This marker alone cannot close a cross-resource Claim creation race:
    /// recheck every durable reservation after marking, before resizing to zero.
    pub async fn begin_retirement(&self, binding: &NativePoolBinding) -> Result<()> {
        let Some(pool) = self.read_retirement_pool(binding).await? else {
            return Ok(());
        };
        if admission_closed(&pool) {
            return Ok(());
        }
        if pool.annotations().contains_key(RETIRING) {
            return Err(rejected(
                "native pool has an unrecognized retirement marker",
            ));
        }
        let patch = json!({"metadata":{"uid":binding.uid,"resourceVersion":pool.resource_version(),
            "annotations":{RETIRING:"true"}}});
        let result = self
            .pools
            .patch(&binding.name, &PatchParams::default(), &Patch::Merge(patch))
            .await;
        let current = self.read_retirement_pool(binding).await?;
        if current.as_ref().is_none_or(admission_closed) {
            return Ok(());
        }
        result.map_err(api_error)?;
        Err(rejected("native pool retirement marker was not retained"))
    }

    pub(super) async fn retirement_pool_absent(&self, binding: &NativePoolBinding) -> Result<bool> {
        Ok(self.read_retirement_pool(binding).await?.is_none())
    }

    pub(super) async fn read_retirement_pool(
        &self,
        binding: &NativePoolBinding,
    ) -> Result<Option<DynamicObject>> {
        // The admission marker is metadata only. Bind the provider read to the
        // original identity without rebuilding its historical Pod spec.
        let digest = model::policy_digest(
            &self.config.namespace,
            &self.config.deployment,
            &binding.pod_policy,
            &binding.spec,
        )?;
        if binding.config_sha256 != digest
            || binding.name != model::pool_name(&digest)
            || !super::super::model::dns_label(&binding.uid)
        {
            return Err(rejected("native retirement binding has another authority"));
        }
        let Some(pool) = self.get_original_retirement_pool(binding).await? else {
            return Ok(None);
        };
        if pool.name_any() != binding.name
            || pool.namespace().as_deref() != Some(self.config.namespace.as_str())
            || !pool.types.as_ref().is_some_and(|types| {
                types.api_version == API_VERSION && types.kind == "SandboxWarmPool"
            })
        {
            return Err(rejected(
                "native retirement pool name, namespace or type changed",
            ));
        }
        if pool.uid().as_deref() != Some(binding.uid.as_str()) {
            return Err(AdapterError::NativePoolBindingUidMismatch);
        }
        if pool.labels().get(OWNER_LABEL) != Some(&self.config.deployment)
            || pool.annotations().get(DIGEST_ANNOTATION) != Some(&binding.config_sha256)
            || pool.resource_version().as_deref().is_none_or(str::is_empty)
            || pool
                .metadata
                .owner_references
                .as_ref()
                .is_some_and(|owners| !owners.is_empty())
        {
            return Err(rejected(
                "native retirement pool ownership metadata changed",
            ));
        }
        Ok(Some(pool))
    }

    /// Deletes only immutable definitions after all surviving capacity has an
    /// exact supplied, upgraded home authority. The caller owns the durable
    /// admission barrier, current-default guard and complete DB allocation check.
    pub async fn retire_pool(
        &self,
        binding: &NativePoolBinding,
        retained_homes: &[HomeVolumeAttachment],
    ) -> Result<bool> {
        Ok(self.retire_pool_outcome(binding, retained_homes).await?
            == NativePoolRetirement::Removed)
    }

    pub(super) async fn retire_pool_outcome(
        &self,
        binding: &NativePoolBinding,
        retained_homes: &[HomeVolumeAttachment],
    ) -> Result<NativePoolRetirement> {
        self.retire_definitions(binding, retained_homes, None, |_, pool| {
            retirement_target(pool)
        })
        .await
    }

    pub(super) async fn retire_definitions(
        &self,
        binding: &NativePoolBinding,
        retained_homes: &[HomeVolumeAttachment],
        guard: Option<&dyn ColdPoolMutationGuard>,
        check_pool: fn(&NativePoolBinding, &DynamicObject) -> Result<bool>,
    ) -> Result<NativePoolRetirement> {
        let (_, pool) = self.retirement_definitions(binding).await?;
        let pool_deleting = pool
            .as_ref()
            .is_some_and(|pool| pool.metadata.deletion_timestamp.is_some());
        if let Some(pool) = &pool {
            let zero = check_pool(binding, pool)?;
            if pool_deleting {
                return Ok(NativePoolRetirement::PendingDeletion);
            }
            if !zero {
                return Ok(NativePoolRetirement::PendingDrain);
            }
        }
        if !self.retirement_inventory(binding, retained_homes).await? {
            return Ok(if pool_deleting {
                NativePoolRetirement::PendingDeletion
            } else {
                NativePoolRetirement::PendingDrain
            });
        }
        // Refresh definitions and all retained authority immediately before CAS.
        let (_, pool) = self.retirement_definitions(binding).await?;
        self.prove_retirement_homes(binding, retained_homes).await?;
        if let Some(pool) = pool {
            if !check_pool(binding, &pool)? || !mutation_allowed(guard, binding).await? {
                return Ok(NativePoolRetirement::PendingDrain);
            }
            if !self
                .delete_retirement_definition(
                    &self.pools,
                    &pool,
                    binding,
                    guard,
                    ColdPoolOperation::PoolDelete,
                )
                .await?
            {
                return Ok(NativePoolRetirement::PendingDeletion);
            }
        }
        // The second inventory also supports restart after the Pool disappeared.
        if !self.retirement_inventory(binding, retained_homes).await? {
            return Ok(NativePoolRetirement::PendingDrain);
        }
        let (template, pool) = self.retirement_definitions(binding).await?;
        if pool.is_some() {
            return Err(rejected("native pool reappeared during retirement"));
        }
        self.prove_retirement_homes(binding, retained_homes).await?;
        if let Some(guard) = guard {
            if !guard
                .confirm_absence(binding, ColdPoolOperation::PoolDelete)
                .await?
            {
                return Ok(NativePoolRetirement::PendingDeletion);
            }
        }
        if let Some(template) = template {
            if !mutation_allowed(guard, binding).await? {
                return Ok(NativePoolRetirement::PendingDrain);
            }
            if !self
                .delete_retirement_definition(
                    &self.templates,
                    &template,
                    binding,
                    guard,
                    ColdPoolOperation::TemplateDelete,
                )
                .await?
            {
                return Ok(NativePoolRetirement::PendingDeletion);
            }
        }
        let (template, pool) = self.retirement_definitions(binding).await?;
        if template.is_some() || pool.is_some() {
            return Ok(NativePoolRetirement::PendingDeletion);
        }
        if self.retirement_inventory(binding, retained_homes).await? {
            if let Some(guard) = guard {
                if !guard
                    .confirm_absence(binding, ColdPoolOperation::TemplateDelete)
                    .await?
                {
                    return Ok(NativePoolRetirement::PendingDeletion);
                }
            }
            Ok(NativePoolRetirement::Removed)
        } else {
            Ok(NativePoolRetirement::PendingDrain)
        }
    }

    async fn delete_retirement_definition(
        &self,
        api: &Api<DynamicObject>,
        original: &DynamicObject,
        binding: &NativePoolBinding,
        guard: Option<&dyn ColdPoolMutationGuard>,
        operation: ColdPoolOperation,
    ) -> Result<bool> {
        let Some(guard) = guard else {
            return delete_definition(api, original).await;
        };
        if original.metadata.deletion_timestamp.is_some() {
            return Ok(false);
        }
        let version = original
            .resource_version()
            .filter(|version| !version.is_empty())
            .ok_or_else(|| rejected("native retirement definition has no CAS identity"))?;
        let namespace = &self.config.namespace;
        let Some(key) = guard
            .admit_dispatch(binding, operation, namespace, &version)
            .await?
        else {
            return Ok(false);
        };
        Ok(
            cold_mutation::send(api, guard, binding, operation, namespace, &version, &key).await?
                && get_retirement_definition(api, &original.name_any(), operation.resource())
                    .await?
                    .is_none(),
        )
    }

    pub(super) async fn recover_retirement_binding(
        &self,
        plan: &NativePoolConfiguration,
    ) -> Result<Option<NativePoolBinding>> {
        if plan.namespace != self.config.namespace || plan.deployment != self.config.deployment {
            return Err(rejected(
                "native retirement plan belongs to another authority",
            ));
        }
        let mut binding = NativePoolBinding {
            spec: plan.spec.clone(),
            pod_policy: plan.pod_policy.clone(),
            name: model::pool_name(&verified_plan_digest(self, plan)?),
            uid: String::new(),
            template_name: String::new(),
            template_uid: String::new(),
            config_sha256: plan.config_sha256.clone(),
        };
        let config = model::binding_config(&self.config, &binding);
        let desired_template = model::template(&config, &plan.spec)?;
        binding.template_name = desired_template.name_any();
        let (template, pool) = tokio::join!(
            self.templates.get_opt(&binding.template_name),
            self.pools.get_opt(&binding.name),
        );
        match (template.map_err(api_error)?, pool.map_err(api_error)?) {
            (Some(template), Some(pool)) => {
                model::verify(&template, &desired_template)?;
                let desired_pool =
                    model::pool(&config, &plan.spec, &template, management::target(&pool)?)?;
                model::verify(&pool, &desired_pool)?;
                Ok(Some(management::binding(
                    &config, &plan.spec, &template, &pool,
                )?))
            }
            (None, None) => {
                // Blank UIDs are used only in this read-only proof. Any matching
                // original name, plan label, or dependent remains a blocker.
                if !self.retirement_inventory(&binding, &[]).await?
                    || self
                        .templates
                        .get_opt(&binding.template_name)
                        .await
                        .map_err(api_error)?
                        .is_some()
                    || self
                        .pools
                        .get_opt(&binding.name)
                        .await
                        .map_err(api_error)?
                        .is_some()
                {
                    return Err(rejected("native retirement still has provider dependants"));
                }
                Ok(None)
            }
            _ => Err(rejected("native retirement found a partial definition")),
        }
    }

    /// Validate each original definition independently so lost deletion replies
    /// and restarts do not require recreating an already removed definition.
    pub(super) async fn get_original_retirement_pool(
        &self,
        binding: &NativePoolBinding,
    ) -> Result<Option<DynamicObject>> {
        get_retirement_definition(&self.pools, &binding.name, super::POOL_RESOURCE).await
    }

    pub(super) async fn retirement_definitions(
        &self,
        binding: &NativePoolBinding,
    ) -> Result<(Option<DynamicObject>, Option<DynamicObject>)> {
        let config = model::binding_config(&self.config, binding);
        let mut desired_template = model::template(&config, &binding.spec)?;
        if binding.config_sha256 != model::recorded_digest(&config, &binding.spec)?
            || binding.template_name != desired_template.name_any()
            || binding.name != model::pool_name(&binding.config_sha256)
            || [&binding.uid, &binding.template_uid]
                .into_iter()
                .any(|s| !super::super::model::dns_label(s))
        {
            return Err(rejected("native retirement binding has another authority"));
        }
        desired_template.metadata.uid = Some(binding.template_uid.clone());
        let (template, pool) = tokio::join!(
            get_retirement_definition(
                &self.templates,
                &binding.template_name,
                super::TEMPLATE_RESOURCE
            ),
            self.get_original_retirement_pool(binding)
        );
        let template = template?;
        if let Some(actual) = &template {
            verify_definition_uid(actual, &binding.template_uid)?;
            verify_definition(actual, &desired_template)?;
        }
        let pool = pool?;
        if let Some(actual) = &pool {
            verify_definition_uid(actual, &binding.uid)?;
            let desired = model::pool(
                &config,
                &binding.spec,
                &desired_template,
                management::target(actual)?,
            )?;
            verify_definition(actual, &desired)?;
            if template.is_none() {
                return Err(rejected("native pool still references a missing template"));
            }
        }
        Ok((template, pool))
    }
}

async fn get_retirement_definition(
    api: &Api<DynamicObject>,
    name: &str,
    resource: &str,
) -> Result<Option<DynamicObject>> {
    match api.get(name).await {
        Ok(definition) => Ok(Some(definition)),
        Err(kube::Error::Api(status))
            if status.code == 404
                && status.reason == "NotFound"
                && status.details.as_ref().is_some_and(|details| {
                    details.group == super::API_GROUP
                        && details.kind == resource
                        && details.name == name
                }) =>
        {
            Ok(None)
        }
        Err(error) => Err(api_error(error)),
    }
}

fn admission_closed(pool: &DynamicObject) -> bool {
    pool.metadata.deletion_timestamp.is_some()
        || pool.annotations().get(RETIRING).map(String::as_str) == Some("true")
}

fn verified_plan_digest(
    pools: &AgentSandboxPools,
    plan: &NativePoolConfiguration,
) -> Result<String> {
    let digest = model::policy_digest(
        &pools.config.namespace,
        &pools.config.deployment,
        &plan.pod_policy,
        &plan.spec,
    )?;
    if digest != plan.config_sha256 {
        return Err(rejected("native retirement plan digest changed"));
    }
    Ok(digest)
}

fn retirement_target(pool: &DynamicObject) -> Result<bool> {
    if pool.annotations().get(RETIRING).map(String::as_str) != Some("true") {
        return Err(rejected(
            "native pool retirement requires its barrier and zero target",
        ));
    }
    Ok(management::target(pool)? == 0)
}

fn verify_definition_uid(actual: &DynamicObject, uid: &str) -> Result<()> {
    if actual.uid().as_deref() != Some(uid) {
        return Err(crate::AdapterError::NativePoolBindingUidMismatch);
    }
    Ok(())
}

fn verify_definition(actual: &DynamicObject, desired: &DynamicObject) -> Result<()> {
    let mut observed = actual.clone();
    observed.metadata.deletion_timestamp = None;
    model::verify(&observed, desired)
}

async fn mutation_allowed(
    guard: Option<&dyn ColdPoolMutationGuard>,
    binding: &NativePoolBinding,
) -> Result<bool> {
    match guard {
        Some(guard) => guard.allows(binding).await,
        None => Ok(true),
    }
}

async fn delete_definition(api: &Api<DynamicObject>, original: &DynamicObject) -> Result<bool> {
    if original.metadata.deletion_timestamp.is_some() {
        return Ok(false);
    }
    let (Some(uid), Some(resource_version)) = (
        original.uid().filter(|uid| !uid.is_empty()),
        original
            .resource_version()
            .filter(|version| !version.is_empty()),
    ) else {
        return Err(rejected("native retirement definition has no CAS identity"));
    };
    let params = DeleteParams {
        propagation_policy: Some(PropagationPolicy::Foreground),
        preconditions: Some(Preconditions {
            uid: Some(uid),
            resource_version: Some(resource_version),
        }),
        ..Default::default()
    };
    let result = api.delete(&original.name_any(), &params).await;
    let current = api.get_opt(&original.name_any()).await.map_err(api_error)?;
    match current {
        None => Ok(true),
        Some(current) if current.uid() != original.uid() => {
            Err(rejected("native retirement definition was replaced"))
        }
        Some(_) => {
            result.map_err(api_error)?;
            Ok(false)
        }
    }
}

//! Cold definitions can retire only while they have no target or dependants.
use super::{
    cold_mutation, management, rejected, retirement, target_fence, AgentSandboxPools,
    ColdPoolMutationGuard, ColdPoolOperation, NativePoolBinding, NativePoolRetirement, Result,
};
use kube::api::DynamicObject;
use kube::ResourceExt;
use std::collections::BTreeMap;

pub(super) const RETIRING: &str = "cma/native-cold-pool-retiring";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ColdPoolHold {
    Target,
    Unsettled,
    Definition,
    Dependants,
}

impl AgentSandboxPools {
    pub(super) async fn cold_pool_discovery(
        &self,
        bindings: &[NativePoolBinding],
        created_before: i64,
    ) -> Result<Vec<Option<ColdPoolHold>>> {
        if bindings.is_empty() {
            return Ok(Vec::new());
        }
        let graph = self.retirement_inventory_snapshot().await?;
        let mut holds = Vec::with_capacity(bindings.len());
        for binding in bindings {
            let hold = match self
                .cold_definition_hold(binding, created_before, false)
                .await
            {
                Ok(Some(hold)) => Some(hold),
                Ok(None) => {
                    match self.verify_retirement_inventory(binding, &[], &BTreeMap::new(), &graph) {
                        Ok(true) => None,
                        Ok(false) => Some(ColdPoolHold::Dependants),
                        Err(crate::AdapterError::Rejected(_)) => Some(ColdPoolHold::Definition),
                        Err(error) => return Err(error),
                    }
                }
                Err(crate::AdapterError::Rejected(_)) => Some(ColdPoolHold::Definition),
                Err(error) => return Err(error),
            };
            holds.push(hold);
        }
        Ok(holds)
    }

    pub(super) async fn cold_pool_hold(
        &self,
        binding: &NativePoolBinding,
        created_before: i64,
        resuming: bool,
    ) -> Result<Option<ColdPoolHold>> {
        if let Some(hold) = self
            .cold_definition_hold(binding, created_before, resuming)
            .await?
        {
            return Ok(Some(hold));
        }
        Ok((!self.retirement_inventory(binding, &[]).await?).then_some(ColdPoolHold::Dependants))
    }

    async fn cold_definition_hold(
        &self,
        binding: &NativePoolBinding,
        created_before: i64,
        resuming: bool,
    ) -> Result<Option<ColdPoolHold>> {
        let (template, pool) = self.retirement_definitions(binding).await?;
        if let Some(pool) = pool {
            if let Some(hold) = check_candidate(binding, &pool, created_before)? {
                return Ok(Some(hold));
            }
            if pool.annotations().contains_key(retirement::RETIRING)
                || (!resuming && pool.annotations().contains_key(RETIRING))
            {
                return Ok(Some(ColdPoolHold::Definition));
            }
        } else if !resuming {
            return Ok(Some(ColdPoolHold::Definition));
        }
        if !resuming && template.is_some_and(|row| row.metadata.deletion_timestamp.is_some()) {
            return Ok(Some(ColdPoolHold::Definition));
        }
        Ok(None)
    }

    /// Persist retirement intent before marking. Callers must recheck all
    /// durable admission authority after the provider acknowledges the barrier.
    pub(super) async fn begin_cold_retirement(
        &self,
        binding: &NativePoolBinding,
        created_before: i64,
        guard: &dyn ColdPoolMutationGuard,
    ) -> Result<bool> {
        let (_, pool) = self.retirement_definitions(binding).await?;
        let Some(pool) = pool else { return Ok(false) };
        if check_candidate(binding, &pool, created_before)?.is_some()
            || !guard.allows(binding).await?
        {
            return Ok(false);
        }
        if pool.annotations().contains_key(RETIRING) {
            return Ok(marked(&pool)?
                && guard.marker_confirmed(binding).await?
                && self.close_admission(binding).await?);
        }
        retirement::admitting(&pool)?;
        if pool.metadata.deletion_timestamp.is_some() {
            return Ok(false);
        }
        let version = pool
            .resource_version()
            .filter(|version| !version.is_empty())
            .ok_or_else(|| rejected("cold pool has no resource version"))?;
        if !self.close_admission(binding).await? {
            return Ok(false);
        }
        let operation = ColdPoolOperation::MarkerPatch;
        let namespace = &self.config.namespace;
        let Some(key) = guard
            .admit_dispatch(binding, operation, namespace, &version)
            .await?
        else {
            return Ok(false);
        };
        if !cold_mutation::send(
            &self.pools,
            guard,
            binding,
            operation,
            namespace,
            &version,
            &key,
        )
        .await?
        {
            return Ok(false);
        }
        let (_, current) = self.retirement_definitions(binding).await?;
        if let Some(current) = current {
            if check_candidate(binding, &current, created_before)?.is_some() {
                return Ok(false);
            }
            if current.annotations().contains_key(RETIRING) {
                return marked(&current);
            }
        }
        Err(rejected("cold pool retirement marker was not retained"))
    }

    pub(super) async fn retire_cold_pool_outcome(
        &self,
        binding: &NativePoolBinding,
        guard: &dyn ColdPoolMutationGuard,
    ) -> Result<NativePoolRetirement> {
        if !self.retirement_admitted(binding).await? || !guard.marker_confirmed(binding).await? {
            return Ok(NativePoolRetirement::PendingDrain);
        }
        self.retire_definitions(binding, &[], Some(guard), |binding, pool| {
            // The delete preconditions use the same version as this read. A
            // target can adopt zero replicas without changing spec.replicas.
            if check_candidate(binding, pool, i64::MAX)?.is_some() {
                return Ok(false);
            }
            marked(pool)
        })
        .await
    }
}

fn marked(pool: &DynamicObject) -> Result<bool> {
    if pool.annotations().contains_key(retirement::RETIRING) {
        return Ok(false);
    }
    if pool.annotations().get(RETIRING).map(String::as_str) != Some("true") {
        return Err(rejected("cold pool retirement requires its barrier"));
    }
    Ok(true)
}

fn check_candidate(
    binding: &NativePoolBinding,
    pool: &DynamicObject,
    created_before: i64,
) -> Result<Option<ColdPoolHold>> {
    if target_fence::retained(pool)?.is_some() {
        return Ok(Some(ColdPoolHold::Target));
    }
    let status = management::status(binding.clone(), pool)?;
    let members = pool.data["status"].get("replicas");
    if status.desired_replicas != 0
        || status.ready_replicas != 0
        || !status.observed
        || members.is_some_and(|count| count.as_u64() != Some(0))
        || pool
            .metadata
            .creation_timestamp
            .as_ref()
            .is_none_or(|created| created.0.as_second() > created_before)
    {
        return Ok(Some(ColdPoolHold::Unsettled));
    }
    Ok(None)
}

#[cfg(test)]
mod tests;
